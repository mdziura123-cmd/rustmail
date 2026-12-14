package pl.rustmail.app

import android.Manifest
import android.annotation.SuppressLint
import android.app.Activity
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.provider.Settings
import android.webkit.WebView
import androidx.core.app.ActivityCompat
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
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

/**
 * Most RustMail ↔ Android. Wywoływany wyłącznie z kodu Rust (src-tauri/src/android.rs), nie ze strony.
 * Aktualizacja jest pobierana i weryfikowana (SHA-256 + podpis Ed25519) po stronie Rust; tutaj tylko
 * przekazujemy gotowy plik systemowemu instalatorowi, który sprawdza jeszcze podpis APK.
 */
@TauriPlugin
class RustMailPlugin(private val activity: Activity) : Plugin(activity) {
    private val channelId = "rustmail-mail"
    private var nextId = 1000

    override fun load(webView: WebView) {
        super.load(webView)
        // Android 13+: powiadomienia wymagają zgody – pytamy raz, przy pierwszym uruchomieniu.
        if (Build.VERSION.SDK_INT >= 33 &&
            ContextCompat.checkSelfPermission(activity, Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
        ) {
            activity.runOnUiThread {
                ActivityCompat.requestPermissions(activity, arrayOf(Manifest.permission.POST_NOTIFICATIONS), 7301)
            }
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
        if (Build.VERSION.SDK_INT >= 26) {
            val nm = activity.getSystemService(NotificationManager::class.java)
            if (nm != null && nm.getNotificationChannel(channelId) == null) {
                nm.createNotificationChannel(NotificationChannel(channelId, "Nowa poczta", NotificationManager.IMPORTANCE_DEFAULT))
            }
        }
        val launch = activity.packageManager.getLaunchIntentForPackage(activity.packageName)
            ?: Intent(activity, activity.javaClass)
        launch.addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP)
        val pi = PendingIntent.getActivity(
            activity, 0, launch, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
        )
        val n = NotificationCompat.Builder(activity, channelId)
            .setSmallIcon(android.R.drawable.ic_dialog_email)
            .setContentTitle(args.title)
            .setContentText(args.body)
            .setStyle(NotificationCompat.BigTextStyle().bigText(args.body))
            .setContentIntent(pi)
            .setAutoCancel(true)
            .build()
        NotificationManagerCompat.from(activity).notify(nextId++, n)
        invoke.resolve()
    }
}
