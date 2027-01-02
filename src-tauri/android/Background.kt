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
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.os.BatteryManager
import android.os.Build
import android.os.IBinder
import android.os.PowerManager
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.util.concurrent.Semaphore
import java.util.concurrent.TimeUnit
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

    /** Zwraca powód obudzenia: 0 nic, 1 nowa poczta, 3 brak połączenia. */
    @JvmStatic external fun waitMail(config: String): Int

    /** Przerywa czekanie; `network` = sieć się zmieniła, stare połączenia są martwe. */
    @JvmStatic external fun wake(network: Boolean)

    @JvmStatic external fun close()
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

    /** Tryb: instant (stałe działanie), periodic (co ok. 15 minut), hourly (co ok. godzinę) albo off. */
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

    fun mark(error: String) {
        try {
            write("last.json", JSONObject().put("at", System.currentTimeMillis()).put("error", error).toString())
        } catch (e: Exception) {
            // brak miejsca – trudno
        }
    }

    fun sinceLast(): Long = System.currentTimeMillis() - last().optLong("at", 0)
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
    fun run(ctx: Context, news: Boolean = false, widget: Boolean = false) {
        val files = BgFiles(ctx)
        // Widżet dodany na ekran: jedno sprawdzenie także przy wyłączonej pracy w tle, wtedy bez powiadomień.
        if ((files.mode() == "off" && !widget) || files.visible()) return
        val wake = ctx.getSystemService(PowerManager::class.java).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "rustmail:check")
        wake.acquire(120_000)
        try {
            // Seria wiadomości ma dać jedno powiadomienie (telefon nie zaśnie, bo trzyma go blokada wyżej).
            if (news) Thread.sleep(1500)
            val config = files.config()
            if (files.mode() == "off") config.put("notify", false)
            val out = JSONObject(Bg.check(config.toString()))
            val notes = out.optJSONArray("notes") ?: JSONArray()
            for (i in 0 until notes.length()) {
                val n = notes.getJSONObject(i)
                Notices.post(ctx, n.optString("title"), n.optString("body"))
            }
            val err = if (out.isNull("error")) "" else out.optString("error")
            files.mark(err)
            Widgets.refresh(ctx)
        } catch (e: Throwable) {
            files.mark(e.message ?: "Błąd")
        } finally {
            if (wake.isHeld) wake.release()
        }
    }
}

/** Uruchamianie i zatrzymywanie pracy w tle zgodnie z ustawieniami. */
object Bgs {
    private const val JOB = 4101
    const val ONCE = 4102

    fun unrestricted(ctx: Context): Boolean =
        ctx.getSystemService(PowerManager::class.java)?.isIgnoringBatteryOptimizations(ctx.packageName) ?: false

    /** Oszczędzanie baterii włączone przez użytkownika albo mało energii: sprawdzamy rzadko i bez stałego połączenia. */
    fun saving(ctx: Context): Boolean {
        if (ctx.getSystemService(PowerManager::class.java)?.isPowerSaveMode == true) return true
        val b = ctx.getSystemService(BatteryManager::class.java) ?: return false
        return !b.isCharging && b.getIntProperty(BatteryManager.BATTERY_PROPERTY_CAPACITY) in 1..15
    }

    fun apply(ctx: Context) {
        val mode = BgFiles(ctx).mode()
        val jobs = ctx.getSystemService(JobScheduler::class.java)
        if (mode == "off") {
            jobs?.cancel(JOB)
        } else if (jobs != null && jobs.getPendingJob(JOB)?.intervalMillis != period(mode)) {
            // Także przy stałym działaniu: gdyby system ubił usługę, poczta i tak zostanie sprawdzona.
            jobs.schedule(
                JobInfo.Builder(JOB, ComponentName(ctx, MailJob::class.java))
                    .setPeriodic(period(mode))
                    .setRequiredNetworkType(JobInfo.NETWORK_TYPE_ANY)
                    .setPersisted(true)
                    .build()
            )
        }
        val svc = Intent(ctx, MailService::class.java)
        if (mode == "instant") startService(ctx) else ctx.stopService(svc)
    }

    /** Jedno sprawdzenie, gdy tylko będzie sieć (pierwsze dane dla widżetu). */
    fun once(ctx: Context) {
        ctx.getSystemService(JobScheduler::class.java)?.schedule(
            JobInfo.Builder(ONCE, ComponentName(ctx, MailJob::class.java))
                .setRequiredNetworkType(JobInfo.NETWORK_TYPE_ANY)
                .build()
        )
    }

    private fun period(mode: String): Long = if (mode == "hourly") 60 * 60_000L else 15 * 60_000L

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
            val ctx = applicationContext
            val files = BgFiles(ctx)
            if (params.jobId == Bgs.ONCE) {
                MailCheck.run(ctx, widget = true)
                if (!MailService.running) {
                    try {
                        Bg.close()
                    } catch (e: Throwable) {
                        // połączenie zamknie serwer
                    }
                }
                jobFinished(params, false)
                return@Thread
            }
            val hour = files.sinceLast() > 45 * 60_000L
            val saving = Bgs.saving(ctx)
            val live = MailService.running && !saving
            // Stałe połączenie samo zgłasza pocztę – tu tylko pilnujemy, czy nie utknęło. Przy oszczędzaniu baterii co godzinę.
            if (hour || (!live && !saving)) {
                MailCheck.run(ctx)
                if (live) MailService.kick(true)
            }
            if (!live) {
                try {
                    Bg.close()
                } catch (e: Throwable) {
                    // połączenie zamknie serwer
                }
            }
            if (!MailService.running && files.mode() == "instant" && Bgs.unrestricted(ctx)) Bgs.startService(ctx)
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
        private val signal = Semaphore(0)

        /** Budzi pętlę: zmiana ustawień, sieci, zasilania albo schowanie aplikacji. */
        fun kick(network: Boolean) {
            signal.release()
            try {
                Bg.wake(network)
            } catch (e: Throwable) {
                // biblioteka jeszcze niezaładowana – pętla i tak ruszy
            }
        }

        /** Czeka bez pracy procesora, aż coś się zmieni albo minie czas. */
        private fun park(ms: Long) {
            signal.tryAcquire(ms, TimeUnit.MILLISECONDS)
            signal.drainPermits()
        }
    }

    @Volatile private var network: Network? = null
    private var transport = -1
    private val netWatch = object : ConnectivityManager.NetworkCallback() {
        override fun onAvailable(n: Network) {
            val changed = network != n
            network = n
            if (changed) kick(true)
        }

        // Przy VPN (np. Tailscale) sieć zostaje ta sama, a zmienia się to, co pod nią: Wi-Fi albo komórka.
        override fun onCapabilitiesChanged(n: Network, c: NetworkCapabilities) {
            val now = (if (c.hasTransport(NetworkCapabilities.TRANSPORT_WIFI)) 1 else 0) +
                (if (c.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR)) 2 else 0)
            val changed = n == network && transport >= 0 && transport != now && now != 0
            if (now != 0) transport = now
            if (changed) kick(true)
        }

        override fun onLost(n: Network) {
            if (network == n) network = null
        }
    }
    private val powerWatch = object : BroadcastReceiver() {
        override fun onReceive(c: Context, i: Intent) = kick(false)
    }

    override fun onCreate() {
        super.onCreate()
        val cm = getSystemService(ConnectivityManager::class.java)
        network = cm?.activeNetwork
        try {
            cm?.registerDefaultNetworkCallback(netWatch)
        } catch (e: Exception) {
            // bez zgłoszeń o sieci zostaje ponawianie co jakiś czas
        }
        val f = IntentFilter(PowerManager.ACTION_POWER_SAVE_MODE_CHANGED)
        f.addAction(Intent.ACTION_BATTERY_LOW)
        f.addAction(Intent.ACTION_BATTERY_OKAY)
        f.addAction(Intent.ACTION_POWER_CONNECTED)
        f.addAction(Intent.ACTION_POWER_DISCONNECTED)
        ContextCompat.registerReceiver(this, powerWatch, f, ContextCompat.RECEIVER_NOT_EXPORTED)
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
        } else {
            // Ponowne wywołanie: aplikacja została schowana albo zmieniły się ustawienia.
            signal.release()
        }
        return START_STICKY
    }

    private fun loop(gen: Int) {
        val ctx = applicationContext
        val files = BgFiles(ctx)
        var check = true
        var news = false
        while (generation.get() == gen) {
            if (files.mode() != "instant") {
                stopSelf()
                break
            }
            if (files.visible()) {
                // Poczty pilnuje aplikacja; schowanie jej budzi tę pętlę (Bgs.startService).
                park(5 * 60_000L)
                check = true
                news = false
                continue
            }
            if (Bgs.saving(ctx)) {
                // Bez stałego połączenia; co ok. godzinę sprawdza MailJob.
                closeQuietly()
                park(6 * 60 * 60_000L)
                check = true
                news = false
                continue
            }
            if (network == null) {
                park(30 * 60_000L)
                continue
            }
            if (check) MailCheck.run(ctx, news)
            val why = try {
                Bg.waitMail(files.config().toString())
            } catch (e: Throwable) {
                Thread.sleep(120_000)
                3
            }
            check = why != 0
            news = why == 1
            // Spokojne odnowienie połączenia też znaczy, że poczta jest sprawdzona.
            if (why == 0 && signal.availablePermits() == 0) files.mark("")
            signal.drainPermits()
        }
        if (generation.get() != gen || !running) closeQuietly()
    }

    private fun closeQuietly() {
        try {
            Bg.close()
        } catch (e: Throwable) {
            // połączenie zamknie serwer
        }
    }

    override fun onDestroy() {
        if (mine != 0) generation.incrementAndGet()
        running = false
        try {
            getSystemService(ConnectivityManager::class.java)?.unregisterNetworkCallback(netWatch)
        } catch (e: Exception) {
            // nie było zarejestrowane
        }
        try {
            unregisterReceiver(powerWatch)
        } catch (e: Exception) {
            // nie było zarejestrowane
        }
        // Pętla kończy się od razu i zamyka połączenia.
        kick(false)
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
