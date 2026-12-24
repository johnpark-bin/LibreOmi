package org.libreomi.app.platform

import java.net.InetAddress
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class McpServerTest {
    private fun pick(vararg addresses: String) = tailnetAddress(addresses.map(InetAddress::getByName))

    @Test
    fun `tailnet 주소만 고르고 IPv4가 먼저다`() {
        assertEquals("100.101.102.103", pick("fd7a:115c:a1e0::1", "10.0.0.2", "100.101.102.103"))
        assertEquals("fd7a:115c:a1e0:0:0:0:0:1", pick("fe80::1", "fd7a:115c:a1e0::1"))
        assertEquals("100.64.0.0", pick("100.64.0.0"))
        assertEquals("100.127.255.255", pick("100.127.255.255"))
    }

    @Test
    fun `범위 밖이면 없다`() {
        assertNull(pick())
        assertNull(pick("100.63.255.255", "100.128.0.0", "192.168.0.2", "fd7a:115c:a1e1::1"))
    }
}
