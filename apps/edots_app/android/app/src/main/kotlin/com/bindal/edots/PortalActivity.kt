package com.bindal.edots

import android.annotation.SuppressLint
import android.app.Activity
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.webkit.CookieManager
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.activity.ComponentActivity
import androidx.activity.OnBackPressedCallback
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.webkit.CookieManagerCompat
import androidx.webkit.WebViewFeature
import org.json.JSONArray
import org.json.JSONObject
import java.net.HttpURLConnection
import java.net.URL
import java.util.Date
import java.util.concurrent.Executors

/**
 * A portal's own sign-in page. The person signs in there themselves; the login that makes (the portal's cookies) goes back
 * to the eDots page that asked, as the add-on for Chrome does it (dashboard/web/public/connect/background.js). No password
 * is read or kept, a CAPTCHA is the person's to do, and the portal is never signed out: its cookies are only put aside here.
 */
class PortalActivity : ComponentActivity() {
    private lateinit var page: WebView
    private lateinit var portal: JSONObject
    private val cookies = CookieManager.getInstance()
    private val main = Handler(Looper.getMainLooper())
    private val asker = Executors.newSingleThreadExecutor()
    private var over = false
    private var unseen = 0
    private var looks = 0

    @SuppressLint("SetJavaScriptEnabled")
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        portal = JSONObject(intent.getStringExtra(PORTAL) ?: return finish())
        page = WebView(this)
        setContentView(page)
        ViewCompat.setOnApplyWindowInsetsListener(page) { view, all ->
            val i = all.getInsets(WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout() or WindowInsetsCompat.Type.ime())
            view.setPadding(i.left, i.top, i.right, i.bottom)
            WindowInsetsCompat.CONSUMED
        }
        cookies.setAcceptThirdPartyCookies(page, true)      // the portal's page and its API are two addresses
        page.settings.javaScriptEnabled = true
        page.settings.domStorageEnabled = true
        page.webViewClient = WebViewClient()
        onBackPressedDispatcher.addCallback(this, object : OnBackPressedCallback(true) {
            override fun handleOnBackPressed() { if (page.canGoBack()) page.goBack() else done("closed") }
        })
        clear()
        page.loadUrl(portal.getString("open"))
        main.postDelayed(::look, 1000)
    }

    private fun look() {
        if (over) return
        val have = cookiesOf(portal.getString("cookies"))
        val need = portal.getJSONArray("need").let { n -> (0 until n.length()).map(n::getString) }
        val missing = need.filter { name -> have.none { it.getString("name") == name && it.getString("value").isNotEmpty() } }
        // without these nobody is in yet, as a rule; still asked now and then, so nobody waits for ever without a word
        if (missing.isNotEmpty() && unseen == 0 && ++looks % 10 != 0) return again()
        val line = cookies.getCookie(portal.getJSONObject("who").getString("url")).orEmpty()
        val agent = page.settings.userAgentString
        asker.execute {
            val seller = whose(portal.getJSONObject("who"), line, agent)
            main.post {
                when {
                    over -> Unit
                    seller.isEmpty() -> { unseen = 0; again() }
                    missing.isNotEmpty() -> if (++unseen < 3) again() else done("failed", why = "You are signed in, but the phone does not see that login (${missing.joinToString()}).")
                    else -> done("in", seller, have)
                }
            }
        }
    }

    private fun again() { main.postDelayed(::look, 1000) }

    /** The portal says itself who is signed in: "" = nobody yet. */
    private fun whose(who: JSONObject, line: String, agent: String): String = try {
        val c = URL(who.getString("url")).openConnection() as HttpURLConnection
        try {
            c.connectTimeout = 10_000
            c.readTimeout = 15_000
            who.optJSONObject("headers")?.let { h -> h.keys().forEach { c.setRequestProperty(it, h.getString(it)) } }
            c.setRequestProperty("Cookie", line)
            c.setRequestProperty("User-Agent", agent)
            c.setRequestProperty("Origin", who.getString("from"))
            c.setRequestProperty("Referer", who.getString("from") + "/")
            if (c.responseCode == 200) found(who.getJSONArray("find"), c.inputStream.bufferedReader().use { it.readText() }) else ""
        } finally { c.disconnect() }
    } catch (_: Exception) { "" }

    private fun cookiesOf(url: String): List<JSONObject> {
        val host = URL(url).host
        if (WebViewFeature.isFeatureSupported(WebViewFeature.GET_COOKIE_INFO)) return CookieManagerCompat.getCookieInfo(cookies, url).map { cookie(it, host) }
        return cookies.getCookie(url).orEmpty().split("; ").filter { "=" in it }.map { cookie(it, host) }
    }

    /** Only this phone forgets them; the portal is not told. */
    private fun clear() {
        for (url in listOf(portal.getString("open"), portal.getString("cookies"))) for (c in cookiesOf(url)) {
            val host = URL(url).host
            val gone = "${c.getString("name")}=; Path=${c.getString("path")}; Max-Age=0"
            cookies.setCookie(url, gone)
            // a cookie of the whole site is forgotten only under that site's name
            generateSequence(host) { it.substringAfter('.', "") }.takeWhile { it.count { ch -> ch == '.' } >= 1 }.forEach { cookies.setCookie(url, "$gone; Domain=$it") }
        }
        cookies.flush()
    }

    private fun done(at: String, seller: String = "", have: List<JSONObject> = emptyList(), why: String = "") {
        if (over) return
        over = true
        answer?.invoke(JSONObject().put("at", at).apply {
            if (at == "in") put("seller", seller).put("cookies", JSONArray(have))
            if (why.isNotEmpty()) put("why", why)
        })
        answer = null
        finish()
    }

    override fun onDestroy() {
        if (::page.isInitialized) {
            if (isFinishing) { done("closed"); clear() }
            page.destroy()
        }
        asker.shutdownNow()
        super.onDestroy()
    }

    companion object {
        private const val PORTAL = "portal"
        /** Who hears how it went. In this process only: a login is never put into an Intent. */
        private var answer: ((JSONObject) -> Unit)? = null

        fun open(from: Activity, portal: JSONObject, tell: (JSONObject) -> Unit) {
            require(listOf("open", "cookies").all { portal.getString(it).startsWith("https://") } && portal.getJSONObject("who").getString("url").startsWith("https://")) { "This portal cannot be opened here." }
            answer?.invoke(JSONObject().put("at", "closed"))
            answer = tell
            from.startActivity(android.content.Intent(from, PortalActivity::class.java).putExtra(PORTAL, portal.toString()))
        }

        fun found(find: JSONArray, said: String): String {
            for (i in 0 until find.length()) Regex(find.getString(i)).find(said)?.let { return it.groupValues.getOrNull(1)?.ifEmpty { "yes" } ?: "yes" }
            return ""
        }

        /** "name=value; Domain=…; Path=…; Secure; HttpOnly; Expires=…" as the add-on gives a cookie. */
        fun cookie(line: String, host: String): JSONObject {
            val parts = line.split(";").map { it.trim() }
            val more = parts.drop(1).associate { it.substringBefore('=').lowercase() to it.substringAfter('=', "") }
            val ends = more["expires"]?.let { runCatching { @Suppress("DEPRECATION") Date.parse(it) / 1000 }.getOrNull() }
            return JSONObject().put("name", parts[0].substringBefore('=')).put("value", parts[0].substringAfter('=', ""))
                .put("domain", more["domain"]?.ifEmpty { null } ?: host).put("path", more["path"]?.ifEmpty { null } ?: "/")
                .put("httpOnly", "httponly" in more).put("secure", "secure" in more).put("expires", ends ?: JSONObject.NULL)
        }
    }
}
