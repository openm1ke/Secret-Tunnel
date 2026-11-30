package dev.secrettunnel.android

import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

class ReleaseUpdatesTest {
    private val name = "SecretTunnel-0.3.24-android.apk"
    private val asset = JSONObject().put("name", name).put("size", 42)
        .put("browser_download_url", "$PROJECT_URL/releases/download/v0.3.24/$name")

    @Test fun publishedVersionAndProjectAssetMustMatch() {
        val json = JSONObject().put("tag_name", "v0.3.24").put("assets", JSONArray().put(asset))
        assertEquals(name, parseAppRelease(json, "0.3.24").apk?.name)
        assertThrows(IllegalArgumentException::class.java) { parseAppRelease(json, "0.3.25") }
        asset.put("browser_download_url", "https://example.org/$name")
        assertNull(parseAppRelease(json).apk)
        json.put("prerelease", true)
        assertThrows(IllegalArgumentException::class.java) { parseAppRelease(json) }
    }

    @Test fun signatureMustBeBoundToTheProjectReleaseAndBounded() {
        val signature = JSONObject().put("name", "SHA256SUMS.txt.sig").put("size", 250)
            .put("browser_download_url", "$PROJECT_URL/releases/download/v0.3.24/SHA256SUMS.txt.sig")
        val json = JSONObject().put("tag_name", "v0.3.24").put("assets", JSONArray().put(asset).put(signature))
        assertNotNull(parseAppRelease(json).signature)
        signature.put("size",1025)
        assertNull(parseAppRelease(json).signature)
        signature.put("size",250).put("browser_download_url","https://example.org/SHA256SUMS.txt.sig")
        assertNull(parseAppRelease(json).signature)
    }

    @Test fun tvSelectsItsOwnApkAndDoesNotFallBackToMobile() {
        val tvName = "SecretTunnel-0.3.24-android-tv.apk"
        val tvAsset = JSONObject().put("name", tvName).put("size", 42)
            .put("browser_download_url", "$PROJECT_URL/releases/download/v0.3.24/$tvName")
        val json = JSONObject().put("tag_name", "v0.3.24").put("assets", JSONArray().put(asset))
        assertNull(parseAppRelease(json, tv = true).apk)
        json.getJSONArray("assets").put(tvAsset)
        assertEquals(tvName, parseAppRelease(json, tv = true).apk?.name)
        assertEquals(name, parseAppRelease(json).apk?.name)
    }

    @Test fun versionsCompareNumerically() {
        assertTrue(compareReleaseVersions("0.3.10", "0.3.9") > 0)
        assertTrue(compareReleaseVersions("0.3.24", "1.0.0") < 0)
        assertEquals(0, compareReleaseVersions("0.3.24", "0.3.24"))
    }
}
