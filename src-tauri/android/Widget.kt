package pl.rustmail.app

import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.ComponentName
import android.content.Context
import android.graphics.Typeface
import android.os.Bundle
import android.text.SpannableString
import android.text.style.StyleSpan
import android.view.View
import android.widget.RemoteViews
import org.json.JSONObject
import java.io.File
import java.text.SimpleDateFormat
import java.util.Calendar
import java.util.Date
import java.util.Locale

/*
 * Widżet na ekran główny: liczba nieprzeczytanych i ostatnie wiadomości. Sam niczego nie pobiera – rysuje plik
 * widget.json, który zapisuje aplikacja i sprawdzanie w tle (src-tauri/src/widget.rs).
 */
class MailWidget : AppWidgetProvider() {
    override fun onEnabled(ctx: Context) {
        mark(ctx)
        // Pierwsze dane od razu, bez czekania na otwarcie aplikacji.
        Bgs.once(ctx)
    }

    override fun onDisabled(ctx: Context) {
        val dir = BgFiles(ctx).dir
        File(dir, "widget.on").delete()
        File(dir, "widget.json").delete()
    }

    override fun onUpdate(ctx: Context, m: AppWidgetManager, ids: IntArray) {
        mark(ctx)
        ids.forEach { Widgets.draw(ctx, m, it) }
    }

    override fun onAppWidgetOptionsChanged(ctx: Context, m: AppWidgetManager, id: Int, o: Bundle) = Widgets.draw(ctx, m, id)

    private fun mark(ctx: Context) {
        try {
            BgFiles(ctx).write("widget.on", "1")
        } catch (e: Exception) {
            // brak miejsca – widżet pokaże zachętę do otwarcia aplikacji
        }
    }
}

object Widgets {
    private class Mail(val from: String, val subject: String, val at: Long, val unread: Boolean)

    fun refresh(ctx: Context) {
        try {
            val m = AppWidgetManager.getInstance(ctx) ?: return
            m.getAppWidgetIds(ComponentName(ctx, MailWidget::class.java)).forEach { draw(ctx, m, it) }
        } catch (e: Exception) {
            // urządzenie bez widżetów
        }
    }

    fun draw(ctx: Context, m: AppWidgetManager, id: Int) {
        val files = BgFiles(ctx)
        val v = RemoteViews(ctx.packageName, R.layout.rm_widget)
        v.setOnClickPendingIntent(R.id.rm_root, Notices.open(ctx))
        v.removeAllViews(R.id.rm_list)
        val data = try {
            files.read("widget.json")?.let { JSONObject(it) }
        } catch (e: Exception) {
            null
        }
        // Druga zasłona oprócz samego pliku: przy blokadzie albo ukrytej treści nic poza liczbą.
        val content = files.config().optBoolean("content", false)
        var unseen = 0
        val mails = ArrayList<Mail>()
        data?.keys()?.forEach { account ->
            val e = data.getJSONObject(account)
            unseen += e.optInt("unseen")
            val rows = e.optJSONArray("rows")
            if (content && rows != null) {
                for (i in 0 until rows.length()) {
                    val r = rows.getJSONObject(i)
                    mails.add(Mail(r.optString("from"), r.optString("subject"), r.optLong("dateMs"), r.optBoolean("unread")))
                }
            }
        }
        val known = data != null && data.length() > 0
        v.setTextViewText(R.id.rm_count, if (known) count(unseen) else "RustMail")
        // W pionie system podaje wysokość jako największą, w poziomie jako najmniejszą.
        val o = m.getAppWidgetOptions(id)
        val tall = ctx.resources.configuration.orientation != android.content.res.Configuration.ORIENTATION_LANDSCAPE
        val h = o.getInt(if (tall) AppWidgetManager.OPTION_APPWIDGET_MAX_HEIGHT else AppWidgetManager.OPTION_APPWIDGET_MIN_HEIGHT, 110)
        val fits = ((h - 52) / 42).coerceIn(0, 6)
        val shown = mails.sortedByDescending { it.at }.take(fits)
        for (x in shown) v.addView(R.id.rm_list, row(ctx, x))
        val hint = when {
            !known -> "Otwórz RustMail, aby wczytać pocztę."
            !content -> "Nadawcy i tematy są ukryte."
            mails.isEmpty() -> "Skrzynka jest pusta."
            else -> null
        }
        v.setViewVisibility(R.id.rm_hint, if (hint != null && fits > 0) View.VISIBLE else View.GONE)
        v.setTextViewText(R.id.rm_hint, hint ?: "")
        m.updateAppWidget(id, v)
    }

    private fun row(ctx: Context, x: Mail): RemoteViews {
        val r = RemoteViews(ctx.packageName, R.layout.rm_widget_row)
        r.setTextViewText(R.id.rm_from, strong(x.from, x.unread))
        r.setTextViewText(R.id.rm_subject, strong(x.subject.ifBlank { "(bez tematu)" }, x.unread))
        r.setTextViewText(R.id.rm_time, time(x.at))
        r.setViewVisibility(R.id.rm_dot, if (x.unread) View.VISIBLE else View.INVISIBLE)
        return r
    }

    private fun strong(t: String, on: Boolean): CharSequence =
        if (!on) t else SpannableString(t).apply { setSpan(StyleSpan(Typeface.BOLD), 0, length, 0) }

    private fun count(n: Int): String = when {
        n == 0 -> "Brak nieprzeczytanych"
        n == 1 -> "1 nieprzeczytana"
        n % 10 in 2..4 && n % 100 !in 12..14 -> "$n nieprzeczytane"
        else -> "$n nieprzeczytanych"
    }

    private fun time(ms: Long): String {
        val day = Calendar.getInstance().apply {
            set(Calendar.HOUR_OF_DAY, 0); set(Calendar.MINUTE, 0); set(Calendar.SECOND, 0); set(Calendar.MILLISECOND, 0)
        }.timeInMillis
        return SimpleDateFormat(if (ms >= day) "HH:mm" else "dd.MM", Locale.ROOT).format(Date(ms))
    }
}
