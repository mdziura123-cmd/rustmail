package pl.rustmail.app

import android.Manifest
import android.annotation.SuppressLint
import android.app.AlarmManager
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.app.job.JobInfo
import android.app.job.JobParameters
import android.app.job.JobScheduler
import android.app.job.JobService
import android.content.BroadcastReceiver
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import android.os.PowerManager
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.util.concurrent.atomic.AtomicInteger

/*
 * Praca w tle: poczta sprawdzana, gdy aplikacja jest schowana albo zamknięta. Wszystko poniżej (poza zapisem
 * ustawień) działa w osobnym procesie „:bg”, bo zamknięcie okna kończy proces aplikacji. Samo sprawdzanie robi
 * Rust (src-tauri/src/bgcheck.rs); tutaj jest tylko uruchamianie i pokazywanie powiadomień.
 */

/** Funkcje z biblioteki Rust. */
object Bg {
    init {
        System.loadLibrary("rustmail_lib")
    }

    @JvmStatic external fun check(config: String): String

    @JvmStatic external fun waitMail(config: String)
}

/** Pliki wspólne procesu aplikacji i procesu w tle (prywatny katalog aplikacji). */
class BgFiles(ctx: Context) {
    val dir = File(ctx.filesDir, "bg").apply { mkdirs() }

    fun read(name: String): String? = try { File(dir, name).readText() } catch (e: Exception) { null }

    fun write(name: String, text: String) {
        val tmp = File(dir, "$name.${android.os.Process.myPid()}.tmp")
        tmp.writeText(text)
        if (!tmp.renameTo(File(dir, name))) throw java.io.IOException("Nie można zapisać pliku $name")
    }

    private fun json(name: String): JSONObject = try { JSONObject(read(name) ?: "{}") } catch (e: Exception) { JSONObject() }

    fun saveConfig(mode: String, config: String) {
        write("config.json", JSONObject(config).put("dir", dir.absolutePath).put("mode", mode).toString())
    }

    fun config(): JSONObject = json("config.json")

    /** Tryb: instant (stałe działanie), periodic (co ok. 15 minut) albo off. */
    fun mode(): String {
        val c = config()
        return if (c.optBoolean("notify", false)) c.optString("mode", "off") else "off"
    }

    fun setVisible(on: Boolean) {
        try {
            if (on) write("visible", android.os.Process.myPid().toString()) else File(dir, "visible").delete()
        } catch (e: Exception) {
            // bez znacznika powiadamia proces w tle
        }
    }

    /** Czy aplikacja jest na ekranie (znacznik po awarii nie liczy się, gdy jej proces już nie istnieje). */
    fun visible(): Boolean {
        val pid = read("visible")?.trim()?.toIntOrNull() ?: return false
        return File("/proc/$pid").exists()
    }

    fun last(): JSONObject = json("last.json")
}

object Notices {
    const val MAIL = "rustmail-mail"
    const val SERVICE = "rustmail-service"
    const val CALENDAR = "rustmail-calendar"
    private val next = AtomicInteger((System.currentTimeMillis() % 1_000_000_000L).toInt())

    fun channels(ctx: Context) {
        val nm = ctx.getSystemService(NotificationManager::class.java) ?: return
        nm.createNotificationChannel(NotificationChannel(MAIL, "Nowa poczta", NotificationManager.IMPORTANCE_DEFAULT))
        nm.createNotificationChannel(NotificationChannel(CALENDAR, "Kalendarz", NotificationManager.IMPORTANCE_HIGH))
        nm.createNotificationChannel(NotificationChannel(SERVICE, "Praca w tle", NotificationManager.IMPORTANCE_MIN).apply { setShowBadge(false) })
    }

    fun open(ctx: Context): PendingIntent {
        val i = ctx.packageManager.getLaunchIntentForPackage(ctx.packageName) ?: Intent(ctx, MainActivity::class.java)
        i.addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP)
        return PendingIntent.getActivity(ctx, 0, i, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
    }

    @SuppressLint("MissingPermission")
    fun post(ctx: Context, title: String, body: String, channel: String = MAIL) {
        if (Build.VERSION.SDK_INT >= 33 &&
            ContextCompat.checkSelfPermission(ctx, Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
        ) return
        channels(ctx)
        val n = NotificationCompat.Builder(ctx, channel)
            .setSmallIcon(android.R.drawable.ic_dialog_email)
            .setContentTitle(title)
            .setContentText(body)
            .setStyle(NotificationCompat.BigTextStyle().bigText(body))
            .setContentIntent(open(ctx))
            .setAutoCancel(true)
            .build()
        NotificationManagerCompat.from(ctx).notify(next.incrementAndGet(), n)
    }
}

/** Jedno sprawdzenie poczty z powiadomieniami. */
object MailCheck {
    @Synchronized
    fun run(ctx: Context) {
        val files = BgFiles(ctx)
        if (files.mode() == "off" || files.visible()) return
        val wake = ctx.getSystemService(PowerManager::class.java).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "rustmail:check")
        wake.acquire(120_000)
        try {
            val out = JSONObject(Bg.check(files.config().toString()))
            val notes = out.optJSONArray("notes") ?: JSONArray()
            for (i in 0 until notes.length()) {
                val n = notes.getJSONObject(i)
                Notices.post(ctx, n.optString("title"), n.optString("body"))
            }
            val err = if (out.isNull("error")) "" else out.optString("error")
            files.write("last.json", JSONObject().put("at", System.currentTimeMillis()).put("error", err).toString())
        } catch (e: Throwable) {
            try {
                files.write("last.json", JSONObject().put("at", System.currentTimeMillis()).put("error", e.message ?: "Błąd").toString())
            } catch (x: Exception) {
                // brak miejsca – trudno
            }
        } finally {
            if (wake.isHeld) wake.release()
        }
    }
}

/** Uruchamianie i zatrzymywanie pracy w tle zgodnie z ustawieniami. */
object Bgs {
    private const val JOB = 4101

    fun unrestricted(ctx: Context): Boolean =
        ctx.getSystemService(PowerManager::class.java)?.isIgnoringBatteryOptimizations(ctx.packageName) ?: false

    fun apply(ctx: Context) {
        val mode = BgFiles(ctx).mode()
        val jobs = ctx.getSystemService(JobScheduler::class.java)
        if (mode == "off") {
            jobs?.cancel(JOB)
        } else if (jobs != null && jobs.getPendingJob(JOB) == null) {
            // Także przy stałym działaniu: gdyby system ubił usługę, poczta i tak zostanie sprawdzona.
            jobs.schedule(
                JobInfo.Builder(JOB, ComponentName(ctx, MailJob::class.java))
                    .setPeriodic(15 * 60_000L)
                    .setRequiredNetworkType(JobInfo.NETWORK_TYPE_ANY)
                    .setPersisted(true)
                    .build()
            )
        }
        val svc = Intent(ctx, MailService::class.java)
        if (mode == "instant") startService(ctx) else ctx.stopService(svc)
    }

    /** Android nie zawsze pozwala uruchomić usługę z tła (np. przy włączonym oszczędzaniu baterii). */
    fun startService(ctx: Context) {
        try {
            ContextCompat.startForegroundService(ctx, Intent(ctx, MailService::class.java))
        } catch (e: Exception) {
            // zostaje sprawdzanie co ok. 15 minut
        }
    }
}

class MailJob : JobService() {
    override fun onStartJob(params: JobParameters): Boolean {
        Thread {
            MailCheck.run(applicationContext)
            if (!MailService.running && BgFiles(applicationContext).mode() == "instant" && Bgs.unrestricted(applicationContext)) {
                Bgs.startService(applicationContext)
            }
            jobFinished(params, false)
        }.start()
        return true
    }

    override fun onStopJob(params: JobParameters): Boolean = false
}

/** Tryb „od razu”: stałe połączenie z serwerem (IMAP IDLE) i stałe, ciche powiadomienie wymagane przez Androida. */
class MailService : Service() {
    companion object {
        @Volatile var running = false
        private val generation = AtomicInteger(0)
    }

    private var mine = 0

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        Notices.channels(this)
        val n: Notification = NotificationCompat.Builder(this, Notices.SERVICE)
            .setSmallIcon(android.R.drawable.ic_dialog_email)
            .setContentTitle("RustMail czeka na nową pocztę")
            .setContentIntent(Notices.open(this))
            .setPriority(NotificationCompat.PRIORITY_MIN)
            .setOngoing(true)
            .setShowWhen(false)
            .build()
        try {
            if (Build.VERSION.SDK_INT >= 34) startForeground(4100, n, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE) else startForeground(4100, n)
        } catch (e: Exception) {
            stopSelf()
            return START_NOT_STICKY
        }
        if (!running) {
            running = true
            mine = generation.incrementAndGet()
            val gen = mine
            Thread({ loop(gen) }, "rustmail-idle").start()
        }
        return START_STICKY
    }

    private fun loop(gen: Int) {
        val ctx = applicationContext
        val files = BgFiles(ctx)
        while (generation.get() == gen) {
            if (files.mode() != "instant") {
                stopSelf()
                return
            }
            if (files.visible()) {
                Thread.sleep(3000)
                continue
            }
            MailCheck.run(ctx)
            try {
                Bg.waitMail(files.config().toString())
            } catch (e: Throwable) {
                Thread.sleep(120_000)
            }
        }
    }

    override fun onDestroy() {
        // Stary wątek kończy się sam po powrocie z oczekiwania.
        if (mine != 0) generation.incrementAndGet()
        running = false
        super.onDestroy()
    }
}

/** Po włączeniu telefonu i po aktualizacji aplikacji. */
class StartReceiver : BroadcastReceiver() {
    override fun onReceive(ctx: Context, intent: Intent) {
        if (intent.action != Intent.ACTION_BOOT_COMPLETED && intent.action != Intent.ACTION_MY_PACKAGE_REPLACED) return
        Bgs.apply(ctx)
        Reminders.schedule(ctx)
    }
}

/** Przypomnienia z kalendarza: listę przygotowuje aplikacja (zna powtarzanie), alarm budzi telefon o właściwej porze. */
object Reminders {
    fun save(ctx: Context, json: String) {
        val f = BgFiles(ctx)
        JSONArray(json)
        f.write("reminders.json", json)
        if (f.read("reminded") == null) f.write("reminded", System.currentTimeMillis().toString())
        schedule(ctx)
    }

    private fun items(f: BgFiles): List<JSONObject> = try {
        val a = JSONArray(f.read("reminders.json") ?: "[]")
        (0 until a.length()).map { a.getJSONObject(it) }
    } catch (e: Exception) {
        emptyList()
    }

    fun schedule(ctx: Context) {
        val f = BgFiles(ctx)
        val done = f.read("reminded")?.trim()?.toLongOrNull() ?: 0L
        val am = ctx.getSystemService(AlarmManager::class.java) ?: return
        val pi = PendingIntent.getBroadcast(
            ctx, 1, Intent(ctx, ReminderReceiver::class.java), PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
        )
        val at = items(f).map { it.optLong("at") }.filter { it > done }.minOrNull()
        if (at == null) {
            am.cancel(pi)
            return
        }
        if (Build.VERSION.SDK_INT < 31 || am.canScheduleExactAlarms()) {
            am.setExactAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, at, pi)
        } else {
            am.setAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, at, pi)
        }
    }

    fun fire(ctx: Context) {
        val f = BgFiles(ctx)
        val now = System.currentTimeMillis()
        val done = f.read("reminded")?.trim()?.toLongOrNull() ?: 0L
        f.write("reminded", now.toString())
        // Starszych niż doba (np. telefon był wyłączony) nie pokazujemy po fakcie.
        items(f).filter { it.optLong("at") in (done + 1)..now && now - it.optLong("at") < 86_400_000L }
            .forEach { Notices.post(ctx, it.optString("title"), it.optString("text"), Notices.CALENDAR) }
        schedule(ctx)
    }
}

class ReminderReceiver : BroadcastReceiver() {
    override fun onReceive(ctx: Context, intent: Intent) = Reminders.fire(ctx)
}
