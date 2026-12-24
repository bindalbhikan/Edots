package com.bindal.edots

import com.bindal.edots.sms.SmsPrefs
import org.json.JSONArray
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class PhoneTest {
    /** The same id gives the same code in worker/guard.js deviceOf: the owner compares the two. */
    @Test fun theCodeIsTheOneEDotsShows() = assertEquals("A99T-MBJR", Device.code("0123456789abcdef0123456789abcdef"))

    @Test fun chosenSenders() {
        assertTrue(SmsPrefs.matches("", "VM-ANY"))
        assertTrue(SmsPrefs.matches(" , ", "VM-ANY"))
        assertTrue(SmsPrefs.matches("dlhvry, sfx", "VM-DLHVRY"))
        assertFalse(SmsPrefs.matches("dlhvry, sfx", "JD-EKART"))
    }

    @Test fun aCookieAsTheAddOnGivesIt() {
        val c = PortalActivity.cookie("session=a=b; Domain=.portal.example; Path=/x; HttpOnly; Expires=Thu, 24 Dec 2026 10:00:00 GMT", "api.portal.example")
        assertEquals(listOf("session", "a=b", ".portal.example", "/x", true, false, 1798106400L), listOf("name", "value", "domain", "path", "httpOnly", "secure", "expires").map(c::get))
        assertEquals("api.portal.example", PortalActivity.cookie("erp.at=1", "api.portal.example").getString("domain"))
    }

    @Test fun whoIsSignedIn() {
        val find = JSONArray(listOf("\"sellerId\":\\s*\"?(\\d+)", "\"user\":\\s*\\{\\s*\""))
        assertEquals("42", PortalActivity.found(find, "{\"sellerId\": \"42\"}"))
        assertEquals("yes", PortalActivity.found(find, "{\"user\": {\"name\"}"))
        assertEquals("", PortalActivity.found(find, "{}"))
    }
}
