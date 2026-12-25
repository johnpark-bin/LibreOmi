package org.libreomi.app.platform

import android.content.Context
import android.net.ConnectivityManager
import android.net.LinkProperties
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.util.Log
import java.net.Inet4Address
import java.net.InetAddress
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import org.libreomi.app.AppData
import uniffi.libreomi.CoreException
import uniffi.libreomi.McpFailure

/** [url]이 있으면 열려 있다. 켰는데 없으면 [failure]가 이유이고, 그것도 없으면 Tailscale 주소가 없다. */
data class McpState(val url: String? = null, val hasToken: Boolean = false, val failure: McpFailure? = null)

/** 설정과 VPN 주소에 맞춰 코어의 MCP 서버를 켜고 끈다. 켜 둔 동안 [McpService]가 프로세스를 붙든다. */
class McpServer(context: Context, private val data: AppData) {
    private val network = context.getSystemService(ConnectivityManager::class.java)
    private val lock = Mutex()

    /** VPN 인터페이스에 있는 tailnet 주소. */
    val address = MutableStateFlow<String?>(null)

    private val current = MutableStateFlow(McpState())
    val state: StateFlow<McpState> = current

    suspend fun follow() {
        watchVpn()
        combine(data.settings.map { it.mcpEnabled }.distinctUntilChanged(), address) { _, _ -> }.collect { refresh() }
    }

    /** 수신은 알리지 않고 끝날 수 있어 화면을 열 때도 부른다. 이미 열려 있으면 그대로 둔다. */
    suspend fun refresh() = lock.withLock {
        val target = address.value.takeIf { data.settings.value.mcpEnabled }
        var failure: McpFailure? = null
        try {
            data.io { if (target == null) mcpStop() else mcpStart(target) }
        } catch (e: McpFailure) {
            Log.w(AndroidLog.TAG, "task=mcp.start result=failed error=${e.javaClass.simpleName}")
            failure = e
        }
        current.value = try {
            val status = data.io { mcpStatus() }
            McpState(status.url, status.hasToken, failure)
        } catch (e: CoreException) {
            Log.w(AndroidLog.TAG, "task=mcp.status result=failed error=${e.javaClass.simpleName}")
            McpState(failure = failure)
        }
    }

    /** 돌려준 토큰은 다시 볼 수 없다. 앞의 토큰은 바로 쓸 수 없다. */
    suspend fun issueToken(): String = data.io { mcpIssueToken() }.also { refresh() }

    suspend fun revokeToken() {
        data.io { mcpRevokeToken() }
        refresh()
    }

    private fun watchVpn() {
        // 통신사도 100.64.0.0/10을 쓰므로 주소만 보지 않고 VPN인지 본다.
        val vpn = NetworkRequest.Builder()
            .addTransportType(NetworkCapabilities.TRANSPORT_VPN)
            .removeCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN)
            .build()
        network.registerNetworkCallback(
            vpn,
            object : ConnectivityManager.NetworkCallback() {
                private var shown: Network? = null

                override fun onLinkPropertiesChanged(network: Network, link: LinkProperties) {
                    shown = network
                    address.value = tailnetAddress(link.linkAddresses.map { it.address })
                }

                override fun onLost(network: Network) {
                    // 새 VPN이 먼저 붙은 뒤에 옛 것이 끊겼다고 올 수 있다.
                    if (network == shown) address.value = null
                }
            },
        )
    }
}

/** Tailscale이 주는 범위의 주소. 클라이언트에 적기 쉬운 IPv4를 먼저 고른다. */
fun tailnetAddress(addresses: List<InetAddress>): String? = addresses
    .filter { address ->
        val b = address.address.map { it.toInt() and 0xff }
        if (address is Inet4Address) b[0] == 100 && b[1] in 64..127 else b.take(6) == listOf(0xfd, 0x7a, 0x11, 0x5c, 0xa1, 0xe0)
    }
    .minByOrNull { it.address.size }
    ?.hostAddress?.substringBefore('%')
