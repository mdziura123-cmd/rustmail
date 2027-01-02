package pl.rustmail.app

import android.Manifest
import android.annotation.SuppressLint
import android.app.Activity
import android.app.NotificationManager
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Color
import android.net.ConnectivityManager
import android.net.Uri
import android.os.Build
import android.provider.Settings
import android.view.View
import android.webkit.WebView
import androidx.core.app.ActivityCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.LifecycleOwner
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import java.io.File

@InvokeArg
class UrlArgs {
    var url: String = ""
}

@InvokeArg
class NotifyArgs {
    var title: String = ""
    var body: String = ""
}

@InvokeArg
class BgArgs {
    var mode: String = "off"
    var config: String = "{}"
}

@InvokeArg
class JsonArgs {
    var json: String = "[]"
}

@InvokeArg
class DataArgs {
    var data: String = ""
}

@InvokeArg
class WhatArgs {
    var what: String = ""
}

@InvokeArg
class BarsArgs {
    var color: String = ""
    var dark: Boolean = false
}

/**
 * Udostępnia instalatorowi pobraną aktualizację. Musi być osobną klasą: Android rozróżnia dostawców po nazwie
 * klasy, a szablon Tauri ma już własny wpis androidx.core.content.FileProvider – drugi taki sam jest pomijany
 * i instalator nie może odczytać pliku („Podczas analizowania pakietu wystąpił problem”).
 */
class UpdateFileProvider : FileProvider()

/**
 * Most RustMail ↔ Android. Wywoływany wyłącznie z kodu Rust (src-tauri/src/android.rs), nie ze strony.
 * Aktualizacja jest pobierana i weryfikowana (SHA-256 + podpis Ed25519) po stronie Rust; tutaj tylko
 * przekazujemy gotowy plik systemowemu instalatorowi, który sprawdza jeszcze podpis APK.
 */
@TauriPlugin
class RustMailPlugin(private val activity: Activity) : Plugin(activity) {
    private val channelId = Notices.MAIL

    override fun load(webView: WebView) {
        super.load(webView)
        Share.receive(activity.intent)
        activity.runOnUiThread {
            // Kolor z ostatniego uruchomienia zamiast białego błysku, zanim wczyta się strona.
            BgFiles(activity).read("color")?.trim()?.toIntOrNull()?.let {
                webView.setBackgroundColor(it)
                activity.findViewById<View>(android.R.id.content)?.setBackgroundColor(it)
            }
            fitSystemBars()
            // Znacznik „aplikacja jest na ekranie”: wtedy powiadamia sama, a proces w tle czeka.
            (activity as? LifecycleOwner)?.lifecycle?.addObserver(object : DefaultLifecycleObserver {
                override fun onResume(owner: LifecycleOwner) = BgFiles(activity).setVisible(true)
                override fun onPause(owner: LifecycleOwner) {
                    val f = BgFiles(activity)
                    f.setVisible(false)
                    // Od teraz poczty pilnuje proces w tle.
                    if (f.mode() == "instant") Bgs.startService(activity)
                }
            })
        }
        // Android 13+: powiadomienia wymagają zgody – pytamy raz, przy pierwszym uruchomieniu.
        if (Build.VERSION.SDK_INT >= 33 &&
            ContextCompat.checkSelfPermission(activity, Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
        ) {
            activity.runOnUiThread {
                ActivityCompat.requestPermissions(activity, arrayOf(Manifest.permission.POST_NOTIFICATIONS), 7301)
            }
        }
    }

    /** Udostępnienie z innej aplikacji, gdy RustMail już działa. */
    override fun onNewIntent(intent: Intent) = Share.receive(intent)

    @Command
    fun sharePending(invoke: Invoke) {
        val r = JSObject()
        r.put("value", Share.pending())
        invoke.resolve(r)
    }

    @Command
    fun shareTake(invoke: Invoke) {
        Thread { invoke.resolve(Share.take(activity)) }.start()
    }

    @Command
    fun widgetRefresh(invoke: Invoke) {
        Widgets.refresh(activity)
        invoke.resolve()
    }

    @Command
    fun bioAvailable(invoke: Invoke) {
        val r = JSObject()
        r.put("value", Bio.available(activity))
        invoke.resolve(r)
    }

    /** Odpowiada tylko raz, nawet gdy system zgłosi i rezygnację, i zamknięcie okna. */
    private fun once(invoke: Invoke): (String?, String?) -> Unit {
        val sent = java.util.concurrent.atomic.AtomicBoolean(false)
        return { data, why ->
            if (sent.compareAndSet(false, true)) {
                val r = JSObject()
                if (data != null) r.put("data", data)
                if (why != null) r.put("why", why)
                invoke.resolve(r)
            }
        }
    }

    @Command
    fun bioSeal(invoke: Invoke) = Bio.seal(activity, invoke.parseArgs(DataArgs::class.java).data, once(invoke))

    @Command
    fun bioOpen(invoke: Invoke) = Bio.open(activity, invoke.parseArgs(DataArgs::class.java).data, once(invoke))

    /**
     * Android rysuje aplikację także pod paskiem stanu i nawigacji. Odsuwamy od nich całą zawartość
     * (i od klawiatury ekranowej, żeby nie zasłaniała pola pisania).
     */
    private fun fitSystemBars() {
        WindowCompat.setDecorFitsSystemWindows(activity.window, false)
        val content = activity.findViewById<View>(android.R.id.content) ?: return
        ViewCompat.setOnApplyWindowInsetsListener(content) { v, insets ->
            val i = insets.getInsets(
                WindowInsetsCompat.Type.systemBars() or
                    WindowInsetsCompat.Type.displayCutout() or
                    WindowInsetsCompat.Type.ime()
            )
            v.setPadding(i.left, i.top, i.right, i.bottom)
            WindowInsetsCompat.CONSUMED
        }
        ViewCompat.requestApplyInsets(content)
    }

    @Command
    fun bgConfigure(invoke: Invoke) {
        val args = invoke.parseArgs(BgArgs::class.java)
        try {
            val f = BgFiles(activity)
            f.saveConfig(args.mode, args.config)
            Bgs.apply(activity)
            val r = JSObject()
            r.put("dir", f.dir.absolutePath)
            invoke.resolve(r)
        } catch (e: Exception) {
            invoke.reject("Nie udało się ustawić pracy w tle: " + (e.message ?: ""))
        }
    }

    @Command
    fun remindersSet(invoke: Invoke) {
        val args = invoke.parseArgs(JsonArgs::class.java)
        try {
            Reminders.save(activity, args.json)
            invoke.resolve()
        } catch (e: Exception) {
            invoke.reject("Nie udało się ustawić przypomnień: " + (e.message ?: ""))
        }
    }

    private fun maker(): String = when (Build.MANUFACTURER.lowercase()) {
        "xiaomi" -> "xiaomi"
        "huawei", "honor" -> "huawei"
        else -> ""
    }

    @SuppressLint("BatteryLife")
    @Command
    fun bgOpen(invoke: Invoke) {
        val details = Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.parse("package:" + activity.packageName))
        // Nazwy ekranów różnią się między wersjami systemu, więc próbujemy po kolei; na końcu szczegóły aplikacji.
        val wanted = if (invoke.parseArgs(WhatArgs::class.java).what != "autostart") {
            listOf(Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, Uri.parse("package:" + activity.packageName)))
        } else if (maker() == "huawei") {
            listOf(
                "com.huawei.systemmanager.startupmgr.ui.StartupNormalAppListActivity",
                "com.huawei.systemmanager.appcontrol.activity.StartupAppControlActivity",
                "com.huawei.systemmanager.optimize.process.ProtectActivity"
            ).map { Intent().setClassName("com.huawei.systemmanager", it) }
        } else {
            listOf(Intent().setClassName("com.miui.securitycenter", "com.miui.permcenter.autostart.AutoStartManagementActivity"))
        }
        for (i in wanted) {
            try {
                activity.startActivity(i.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
                invoke.resolve()
                return
            } catch (e: Exception) {
                // następny
            }
        }
        openSettings(invoke, details)
    }

    @Command
    fun setBars(invoke: Invoke) {
        val args = invoke.parseArgs(BarsArgs::class.java)
        val color = try {
            Color.parseColor(args.color)
        } catch (e: Exception) {
            invoke.reject("Nieprawidłowy kolor.")
            return
        }
        try {
            BgFiles(activity).write("color", color.toString())
        } catch (e: Exception) {
            // tylko wygląd startu
        }
        activity.runOnUiThread {
            activity.findViewById<View>(android.R.id.content)?.setBackgroundColor(color)
            val c = WindowCompat.getInsetsController(activity.window, activity.window.decorView)
            c.isAppearanceLightStatusBars = !args.dark
            c.isAppearanceLightNavigationBars = !args.dark
            invoke.resolve()
        }
    }

    @Command
    fun moveToBack(invoke: Invoke) {
        activity.runOnUiThread {
            activity.moveTaskToBack(true)
            invoke.resolve()
        }
    }

    @Command
    fun openUrl(invoke: Invoke) {
        val args = invoke.parseArgs(UrlArgs::class.java)
        val uri = Uri.parse(args.url.trim())
        val scheme = uri.scheme?.lowercase()
        if (scheme != "https" && scheme != "http" && scheme != "mailto") {
            invoke.reject("Niedozwolony adres.")
            return
        }
        try {
            activity.startActivity(Intent(Intent.ACTION_VIEW, uri).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
            invoke.resolve()
        } catch (e: Exception) {
            invoke.reject("Brak aplikacji, która otworzy ten adres.")
        }
    }

    /** Pobieranie z wyprzedzeniem działa tylko w sieci bez limitu danych (zwykle Wi-Fi) i bez oszczędzania danych. */
    @Command
    fun unmetered(invoke: Invoke) {
        val cm = activity.getSystemService(ConnectivityManager::class.java)
        val r = JSObject()
        r.put("value", cm != null && cm.activeNetwork != null && !cm.isActiveNetworkMetered)
        invoke.resolve(r)
    }

    @Command
    fun canInstall(invoke: Invoke) {
        val ok = Build.VERSION.SDK_INT < 26 || activity.packageManager.canRequestPackageInstalls()
        val r = JSObject()
        r.put("value", ok)
        invoke.resolve(r)
    }

    @Command
    fun openInstallSettings(invoke: Invoke) {
        try {
            val i = Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:" + activity.packageName))
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            activity.startActivity(i)
            invoke.resolve()
        } catch (e: Exception) {
            invoke.reject("Nie można otworzyć ustawień instalowania aplikacji.")
        }
    }

    private fun updateFile(): File {
        val dir = File(activity.cacheDir, "updates")
        dir.mkdirs()
        return File(dir, "RustMail-update.apk")
    }

    @Command
    fun updatePath(invoke: Invoke) {
        val r = JSObject()
        r.put("path", updateFile().absolutePath)
        invoke.resolve(r)
    }

    @Command
    fun installApk(invoke: Invoke) {
        val f = updateFile()
        if (!f.isFile) {
            invoke.reject("Brak pobranego pliku aktualizacji.")
            return
        }
        try {
            val uri = FileProvider.getUriForFile(activity, activity.packageName + ".updates", f)
            val i = Intent(Intent.ACTION_VIEW)
                .setDataAndType(uri, "application/vnd.android.package-archive")
                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
            activity.startActivity(i)
            invoke.resolve()
        } catch (e: Exception) {
            invoke.reject("Nie można otworzyć instalatora Androida: " + (e.message ?: ""))
        }
    }

    private fun manager(): NotificationManager? = activity.getSystemService(NotificationManager::class.java)

    private fun ensureChannel() = Notices.channels(activity)

    @Command
    fun notifyStatus(invoke: Invoke) {
        ensureChannel()
        val ch = manager()?.getNotificationChannel(channelId)
        val r = JSObject()
        r.put("allowed", NotificationManagerCompat.from(activity).areNotificationsEnabled())
        r.put("channel", ch == null || ch.importance != NotificationManager.IMPORTANCE_NONE)
        r.put("battery", Bgs.unrestricted(activity))
        r.put("maker", maker())
        val last = BgFiles(activity).last()
        r.put("lastAt", last.optLong("at", 0))
        r.put("lastError", last.optString("error", ""))
        invoke.resolve(r)
    }

    @Command
    fun notifyAsk(invoke: Invoke) {
        val perm = Manifest.permission.POST_NOTIFICATIONS
        // Po odmowie Android pokazuje pytanie jeszcze najwyżej raz (wtedy rationale = true); potem zostają tylko ustawienia.
        if (Build.VERSION.SDK_INT >= 33 &&
            ContextCompat.checkSelfPermission(activity, perm) != PackageManager.PERMISSION_GRANTED &&
            ActivityCompat.shouldShowRequestPermissionRationale(activity, perm)
        ) {
            activity.runOnUiThread { ActivityCompat.requestPermissions(activity, arrayOf(perm), 7301) }
            invoke.resolve()
            return
        }
        openSettings(invoke, Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS))
    }

    @Command
    fun notifySettings(invoke: Invoke) {
        ensureChannel()
        val i = if (NotificationManagerCompat.from(activity).areNotificationsEnabled()) {
            Intent(Settings.ACTION_CHANNEL_NOTIFICATION_SETTINGS).putExtra(Settings.EXTRA_CHANNEL_ID, channelId)
        } else {
            Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS)
        }
        openSettings(invoke, i)
    }

    private fun openSettings(invoke: Invoke, i: Intent) {
        try {
            activity.startActivity(i.putExtra(Settings.EXTRA_APP_PACKAGE, activity.packageName).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
            invoke.resolve()
        } catch (e: Exception) {
            invoke.reject("Nie można otworzyć ustawień powiadomień Androida.")
        }
    }

    @SuppressLint("MissingPermission")
    @Command
    fun notify(invoke: Invoke) {
        val args = invoke.parseArgs(NotifyArgs::class.java)
        if (Build.VERSION.SDK_INT >= 33 &&
            ContextCompat.checkSelfPermission(activity, Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
        ) {
            invoke.reject("Brak zgody na powiadomienia (Ustawienia Androida → Aplikacje → RustMail → Powiadomienia).")
            return
        }
        ensureChannel()
        Notices.post(activity, args.title, args.body)
        invoke.resolve()
    }
}
