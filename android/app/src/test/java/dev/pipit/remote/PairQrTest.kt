package dev.pipit.remote

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class PairQrTest {
    @Test
    fun parsesValidPairUri() {
        val payload = PairQr.parse(
            "pipit://pair?host=192.0.2.10&port=8443&code=482913&fp=7bbda0f63c6f38d2",
        )
        assertEquals("192.0.2.10", payload?.host)
        assertEquals(8443, payload?.port)
        assertEquals("482913", payload?.code)
        assertEquals("7BBDA0F63C6F38D2", payload?.fingerprint)
    }

    @Test
    fun defaultsPortAndDecodesEscapedHost() {
        val payload = PairQr.parse("pipit://pair?host=fd00%3A%3A1&code=123456&fp=AAAA-BBBB-CCCC-DDDD")
        assertEquals("fd00::1", payload?.host)
        assertEquals(8443, payload?.port)
        assertEquals("AAAABBBBCCCCDDDD", payload?.fingerprint)
    }

    @Test
    fun rejectsBadPayloads() {
        assertNull(PairQr.parse("https://example.com"))
        assertNull(PairQr.parse("pipit://pair?host=&port=8443&code=123456&fp=AAAAAAAAAAAAAAAA"))
        assertNull(PairQr.parse("pipit://pair?host=1.2.3.4&port=8443&code=12345&fp=AAAAAAAAAAAAAAAA"))
        assertNull(PairQr.parse("pipit://pair?host=1.2.3.4&port=99999&code=123456&fp=AAAAAAAAAAAAAAAA"))
        assertNull(PairQr.parse("pipit://pair?host=1.2.3.4&port=8443&code=123456&fp=1234"))
        assertNull(PairQr.parse("pipit://pair?host=evil.com/path&port=8443&code=123456&fp=AAAAAAAAAAAAAAAA"))
        assertNull(PairQr.parse("pipit://pair?host=user%40evil.com&port=8443&code=123456&fp=AAAAAAAAAAAAAAAA"))
        assertNull(PairQr.parse("pipit://pair?host=bad%20host&port=8443&code=123456&fp=AAAAAAAAAAAAAAAA"))
        assertNull(PairQr.parse("pipit://pair?host=-bad.example&port=8443&code=123456&fp=AAAAAAAAAAAAAAAA"))
    }

    @Test
    fun rotatesLuminance() {
        val data = byteArrayOf(1, 2, 3, 4, 5, 6)
        val rotated = rotateY(data, 3, 2, 90)!!
        assertEquals(2, rotated.width)
        assertEquals(3, rotated.height)
        // Source row [1,2,3] -> right column top-to-bottom in clockwise rotation.
        assertEquals(4, rotated.data[0].toInt())
        assertEquals(1, rotated.data[1].toInt())
        assertEquals(6, rotated.data[4].toInt())
        assertEquals(3, rotated.data[5].toInt())
    }
}
