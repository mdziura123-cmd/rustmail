package pl.rustmail.app

import android.app.Activity
import android.content.ContentResolver
import android.content.Intent
import android.net.Uri
import android.provider.OpenableColumns
import app.tauri.plugin.JSArray
import app.tauri.plugin.JSObject
import java.io.File

/**
 * Pliki i tekst z innej aplikacji („Udostępnij”) oraz linki mailto. Każda aplikacja może tu coś przysłać, dlatego
 * przyjmowane są tylko adresy content:// innych aplikacji: file:// albo adres RustMail mógłby wskazać nasze
 * prywatne pliki i dołączyć je do wiadomości.
 */
object Share {
    private const val MAX_FILES = 20
    private const val MAX_BYTES = 20L * 1024 * 1024
    private const val MAX_TEXT = 200_000

    @Volatile private var waiting: Intent? = null

    fun pending(): Boolean = waiting != null

    fun receive(i: Intent?) {
        // Otwarcie z listy ostatnich aplikacji powtarza dawne polecenie – to nie jest nowe udostępnienie.
        if (i == null || (i.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY) != 0) return
        val mail = i.data?.scheme?.lowercase() == "mailto"
        val ours = when (i.action) {
            Intent.ACTION_SEND, Intent.ACTION_SEND_MULTIPLE -> true
            Intent.ACTION_SENDTO, Intent.ACTION_VIEW -> mail
            else -> false
        }
        if (ours) waiting = i
    }

    /** Kopiuje pliki do katalogu podręcznego. Wywoływane poza głównym wątkiem. */
    fun take(a: Activity): JSObject {
        val out = JSObject()
        val i = waiting
        waiting = null
        out.put("pending", i != null)
        if (i == null) return out
        val dir = File(a.cacheDir, "share")
        dir.deleteRecursively()
        dir.mkdirs()
        val files = JSArray()
        var error = ""
        try {
            if (i.data?.scheme?.lowercase() == "mailto") {
                out.put("mailto", i.dataString.orEmpty().take(MAX_TEXT))
            }
            out.put("text", i.getCharSequenceExtra(Intent.EXTRA_TEXT)?.toString().orEmpty().take(MAX_TEXT))
            out.put("subject", i.getStringExtra(Intent.EXTRA_SUBJECT).orEmpty().take(500))
            out.put("to", i.getStringArrayExtra(Intent.EXTRA_EMAIL)?.take(50)?.joinToString(", ").orEmpty().take(5000))
            val uris = streams(i)
            if (uris.size > MAX_FILES) error = "Dołączono pierwsze $MAX_FILES plików (więcej naraz się nie da)."
            var left = MAX_BYTES
            for ((n, uri) in uris.take(MAX_FILES).withIndex()) {
                if (!foreign(a, uri)) {
                    error = "Nie można dołączyć pliku z tego miejsca."
                    continue
                }
                val f = File(dir, "$n")
                val size = copy(a.contentResolver, uri, f, left)
                if (size < 0) {
                    f.delete()
                    error = "Załączniki mogą mieć łącznie najwyżej 20 MB – część plików pominięto."
                    continue
                }
                left -= size
                val o = JSObject()
                o.put("path", f.absolutePath)
                o.put("name", name(a.contentResolver, uri))
                o.put("mime", a.contentResolver.getType(uri).orEmpty())
                files.put(o)
            }
        } catch (e: Exception) {
            error = "Nie udało się odczytać udostępnionych plików."
        }
        out.put("files", files)
        out.put("error", error)
        return out
    }

    @Suppress("DEPRECATION")
    private fun streams(i: Intent): List<Uri> = when (i.action) {
        Intent.ACTION_SEND -> listOfNotNull(i.getParcelableExtra<Uri>(Intent.EXTRA_STREAM))
        Intent.ACTION_SEND_MULTIPLE -> i.getParcelableArrayListExtra<Uri>(Intent.EXTRA_STREAM).orEmpty().filterNotNull()
        else -> emptyList()
    }

    private fun foreign(a: Activity, uri: Uri): Boolean {
        val host = uri.authority?.substringAfterLast('@')?.lowercase() ?: return false
        return uri.scheme == ContentResolver.SCHEME_CONTENT && !host.startsWith(a.packageName.lowercase())
    }

    private fun name(r: ContentResolver, uri: Uri): String = try {
        r.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
            if (c.moveToFirst()) c.getString(0) else null
        }
    } catch (e: Exception) {
        null
    } ?: uri.lastPathSegment.orEmpty()

    /** Liczba skopiowanych bajtów albo -1, gdy plik przekracza limit. */
    private fun copy(r: ContentResolver, uri: Uri, to: File, limit: Long): Long {
        val input = r.openInputStream(uri) ?: throw java.io.IOException("Brak pliku")
        var total = 0L
        input.use { s ->
            to.outputStream().use { o ->
                val buf = ByteArray(64 * 1024)
                while (total <= limit) {
                    val n = s.read(buf)
                    if (n < 0) break
                    total += n
                    o.write(buf, 0, n)
                }
            }
        }
        return if (total > limit) -1 else total
    }
}
