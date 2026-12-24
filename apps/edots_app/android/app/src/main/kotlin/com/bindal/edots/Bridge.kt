package com.bindal.edots

import android.Manifest
import android.annotation.SuppressLint
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.PowerManager
import android.provider.Settings
import android.webkit.WebView
import androidx.core.view.WindowCompat
import androidx.webkit.JavaScriptReplyProxy
import androidx.webkit.WebViewCompat
import com.bindal.edots.agent.AgentPrefs
import com.bindal.edots.agent.AgentService
import com.bindal.edots.sms.SmsImport
import com.bindal.edots.sms.SmsPrefs
import com.bindal.edots.sms.SmsService
import com.bindal.edots.sms.SmsUpload
import org.json.JSONArray
import org.json.JSONObject
import java.io.IOException
import kotlin.concurrent.thread

/**
 * What the eDots page may ask of this phone: `window.edotsPhone` (dashboard/web/lib/phone.ts). Only the dashboard's own
 * address in the main frame gets it. A message is {id, do, ...}; its answer {id, ok, value | error}; {event, ...} comes unasked.
 */
class Bridge(private val app: MainActivity, private val page: WebView) {
    private class No(message: String) : Exception(message)
    private val speech = Speech(app)
    fun quiet() = speech.end("")
    private var light: Boolean? = null
    /** Clock and battery readable on the page's look; again whenever the app is in front, since Android's start picture and its questions change them. */
    fun bars() { light?.let { app.ground(it); WindowCompat.getInsetsController(app.window, app.window.decorView).apply { isAppearanceLightStatusBars = !it; isAppearanceLightNavigationBars = !it; isAppearanceLightStatusBars = it; isAppearanceLightNavigationBars = it } } }

    fun attach() = WebViewCompat.addWebMessageListener(page, "edotsPhone", setOf(BuildConfig.HOME)) { _, message, _, isMainFrame, reply ->
        if (!isMainFrame) return@addWebMessageListener
        val asked = runCatching { JSONObject(message.data.orEmpty()) }.getOrNull() ?: return@addWebMessageListener
        try { answer(asked, reply) } catch (e: Exception) { reply.no(asked, e) }
    }

    private fun JavaScriptReplyProxy.say(what: JSONObject) { runCatching { postMessage(what.toString()) } }     // the page may be gone
    private fun JavaScriptReplyProxy.yes(asked: JSONObject, value: Any?) = app.runOnUiThread { say(JSONObject().put("id", asked.opt("id")).put("ok", true).put("value", value ?: JSONObject.NULL)) }
    private fun JavaScriptReplyProxy.no(asked: JSONObject, e: Exception) = app.runOnUiThread {
        val words = if (e is IOException) "No internet. Try again." else e.message?.takeIf { e is No || e is IllegalStateException || e is IllegalArgumentException } ?: "The phone could not do this."
        say(JSONObject().put("id", asked.opt("id")).put("ok", false).put("error", words))
    }
    private fun behind(asked: JSONObject, reply: JavaScriptReplyProxy, work: () -> Any?) {
        thread(name = "edots-bridge") { try { reply.yes(asked, work()) } catch (e: Exception) { reply.no(asked, e) } }
    }

    private fun answer(asked: JSONObject, reply: JavaScriptReplyProxy) {
        when (asked.optString("do")) {
            "state" -> reply.yes(asked, state())
            "device" -> reply.yes(asked, JSONObject().put("id", Device.id(app)).put("model", Device.model))     // for the app API only
            "bars" -> { light = asked.optBoolean("light"); bars(); reply.yes(asked, null) }
            "permissions" -> app.ask(PERMISSIONS) { reply.yes(asked, state()) }
            "battery" -> { askBattery(); reply.yes(asked, state()) }
            "autostart" -> { openAutostart(); reply.yes(asked, null) }
            "settings" -> { openSettings(); reply.yes(asked, null) }
            "sms-start" -> { smsStart(asked); reply.yes(asked, state()) }
            "sms-stop" -> { SmsPrefs.turnOff(app); SmsService.stop(app); SmsPrefs.addLog(app, "SMS off"); reply.yes(asked, state()) }
            // whether an administrator has let this phone in: {approved, blocked, sent}, or null while that is not known
            "sms-access" -> behind(asked, reply) { if (SmsPrefs.isOn(app)) SmsUpload.access(app) else null }
            "listen" -> app.ask(listOf(Manifest.permission.RECORD_AUDIO)) {
                try { speech.start { said -> reply.say(said.put("event", "heard").put("for", asked.opt("id"))) }; reply.yes(asked, null) } catch (e: Exception) { reply.no(asked, e) }
            }
            "listen-stop" -> { speech.stop(); reply.yes(asked, null) }
            "sms-old" -> {
                if (!SmsPrefs.isOn(app) || !app.granted(Manifest.permission.READ_SMS)) throw No("Turn SMS on and allow SMS first.")
                val days = asked.optInt("days", 60).coerceIn(1, 365)
                behind(asked, reply) { SmsImport.run(app, days) }
            }
            "sms-test" -> {
                if (!SmsPrefs.isOn(app)) throw No("Turn SMS on first.")
                behind(asked, reply) {
                    when (SmsUpload.send(app, "TEST", "Test message from ${SmsPrefs.name(app)}", System.currentTimeMillis(), "SIM ?", null, "test", 8_000, 60_000)) {
                        SmsUpload.Outcome.DONE -> "sent"
                        else -> throw No(SmsPrefs.log(app).lineSequence().firstOrNull()?.substringAfter("  ").orEmpty().ifEmpty { "The test SMS did not go through." })
                    }
                }
            }
            "agent-start" -> {
                val token = asked.optString("token").trim()
                if (token.length < 40) throw No("This phone got no key for Agent mode.")
                AgentPrefs.turnOn(app, BuildConfig.WORKER, token)
                AgentService.start(app)
                reply.yes(asked, state())
            }
            "agent-stop" -> { AgentPrefs.turnOff(app); AgentService.stop(app); reply.yes(asked, state()) }
            "update" -> behind(asked, reply) { AppUpdates.latest() }
            "install" -> behind(asked, reply) { AppUpdates.install(app) }
            "sign-in" -> {
                PortalActivity.open(app, asked.getJSONObject("portal")) { said -> app.runOnUiThread { reply.say(said.put("event", "sign-in").put("for", asked.opt("id"))) } }
                reply.yes(asked, null)
            }
            else -> throw No("This app is too old for that. Update it.")
        }
    }

    private fun smsStart(asked: JSONObject) {
        val name = asked.optString("name").replace(Regex("\\s+"), " ").trim()
        val sim = asked.optString("sim")
        val senders = asked.optString("senders").trim()
        if (name.length !in 2..40) throw No("The name needs 2 to 40 characters.")
        if (sim !in listOf("", "SIM 1", "SIM 2") || senders.length > 500) throw No("Choose both SIMs, SIM 1 or SIM 2.")
        if (!app.granted(Manifest.permission.RECEIVE_SMS)) throw No("Allow SMS for eDots first.")
        SmsPrefs.turnOn(app, name, sim, BuildConfig.WORKER, senders)
        SmsPrefs.addLog(app, "SMS on: $name, ${sim.ifEmpty { "both SIMs" }}")
        SmsService.start(app)
        // registered at once, so the phone is listed to be let in before its first SMS
        val context = app.applicationContext
        thread(name = "edots-sms-register") { try { SmsUpload.register(context, 8_000, 25_000) } catch (_: IOException) { /* at the first SMS */ } }
    }

    private fun lines(log: String) = JSONArray(log.lines().filter { it.isNotBlank() })
    private fun state() = JSONObject()
        .put("app", JSONObject().put("version", BuildConfig.VERSION_NAME).put("build", BuildConfig.VERSION_CODE))
        .put("device", JSONObject().put("code", Device.code(Device.id(app))).put("model", Device.model).put("maker", Build.MANUFACTURER))
        .put("allowed", JSONObject()
            .put("sms", app.granted(Manifest.permission.RECEIVE_SMS) && app.granted(Manifest.permission.READ_SMS))
            .put("notifications", Build.VERSION.SDK_INT < 33 || app.granted(Manifest.permission.POST_NOTIFICATIONS))
            .put("battery", app.getSystemService(PowerManager::class.java).isIgnoringBatteryOptimizations(app.packageName)))
        .put("sms", JSONObject().put("on", SmsPrefs.isOn(app)).put("name", SmsPrefs.name(app)).put("sim", SmsPrefs.sim(app)).put("senders", SmsPrefs.senders(app))
            .put("registered", SmsPrefs.token(app).isNotEmpty()).put("sent", SmsPrefs.sent(app)).put("last", SmsPrefs.lastSent(app)).put("log", lines(SmsPrefs.log(app))))
        .put("agent", JSONObject().put("on", AgentPrefs.isOn(app)).put("lastPoll", AgentPrefs.lastPoll(app)).put("lastJob", AgentPrefs.lastJob(app)).put("log", lines(AgentPrefs.log(app))))

    @SuppressLint("BatteryLife")    // a business app its owner installs by hand: they choose to keep it awake
    private fun askBattery() {
        if (!app.getSystemService(PowerManager::class.java).isIgnoringBatteryOptimizations(app.packageName))
            app.startActivity(Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, Uri.parse("package:${app.packageName}")))
    }
    private fun openSettings() = app.startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.parse("package:${app.packageName}")))
    /** The maker's own "auto-start" page: these phones stop an app without it, also with the battery exemption. */
    private fun openAutostart() {
        for ((pkg, page) in AUTOSTART) try { return app.startActivity(Intent().setClassName(pkg, page)) } catch (_: Exception) { /* not this maker's */ }
        openSettings()
    }

    companion object {
        val PERMISSIONS = buildList {
            add(Manifest.permission.RECEIVE_SMS)
            add(Manifest.permission.READ_SMS)
            if (Build.VERSION.SDK_INT >= 33) add("android.permission.POST_NOTIFICATIONS")
        }
        private val AUTOSTART = listOf(
            "com.miui.securitycenter" to "com.miui.permcenter.autostart.AutoStartManagementActivity",
            "com.coloros.safecenter" to "com.coloros.safecenter.permission.startup.StartupAppListActivity",
            "com.coloros.safecenter" to "com.coloros.safecenter.startupapp.StartupAppListActivity",
            "com.oplus.safecenter" to "com.oplus.safecenter.permission.startup.StartupAppListActivity",
            "com.vivo.permissionmanager" to "com.vivo.permissionmanager.activity.BgStartUpManagerActivity",
            "com.iqoo.secure" to "com.iqoo.secure.ui.phoneoptimize.BgStartUpManager",
            "com.huawei.systemmanager" to "com.huawei.systemmanager.startupmgr.ui.StartupNormalAppListActivity",
            "com.samsung.android.lool" to "com.samsung.android.sm.battery.ui.BatteryActivity",
        )
    }
}
