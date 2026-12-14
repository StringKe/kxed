package dev.kxed.webview

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class KxedSubAppOriginTest {
    @Test
    fun rejectsTraversalAndCrossOriginHosts() {
        assertTrue(KxedSubAppOrigin.isValidAppId("game.wingo_1"))
        assertFalse(KxedSubAppOrigin.isValidAppId("../host"))
        assertFalse(KxedSubAppOrigin.isValidAppId("game/other"))

        assertEquals("subapp-game.a.kxed.local", KxedSubAppOrigin.subHost("game.a"))
        assertEquals(
            "kxed-app://subapp-game.a/index.html",
            KxedSubAppOrigin.resolveAssetUriIfAuthorized("game.a", "subapp-game.a.kxed.local", "/index.html"),
        )
        assertNull(
            KxedSubAppOrigin.resolveAssetUriIfAuthorized("game.a", "app.kxed.local", "/index.html"),
        )
        assertNull(
            KxedSubAppOrigin.resolveAssetUriIfAuthorized("game.a", "subapp-game.b.kxed.local", "/secret.json"),
        )
    }
}
