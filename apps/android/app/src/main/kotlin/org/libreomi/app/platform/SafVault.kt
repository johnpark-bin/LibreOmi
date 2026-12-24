package org.libreomi.app.platform

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.DocumentsContract
import android.provider.DocumentsContract.Document
import java.io.FileNotFoundException
import java.io.IOException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch
import uniffi.libreomi.PlatformFailure
import uniffi.libreomi.Settings
import uniffi.libreomi.VaultFolder

/**
 * 폴더 선택기로 고른 폴더. 설정의 `vaultFolder`에는 트리 URI를 둔다.
 *
 * SAF에는 경로로 여는 함수가 없어 폴더마다 자식을 훑는다. 찾은 폴더의 문서 ID는 기억한다.
 */
class SafVault(context: Context) : VaultFolder {
    private val resolver = context.contentResolver

    @Volatile
    private var tree: Uri? = null
    private val folders = mutableMapOf<String, String>()

    fun follow(settings: StateFlow<Settings>, scope: CoroutineScope) {
        scope.launch { settings.collect { use(it.vaultFolder) } }
    }

    @Synchronized
    private fun use(folder: String) {
        val next = folder.takeIf { it.isNotEmpty() }?.let(Uri::parse)
        if (next != tree) folders.clear()
        tree = next
    }

    /**
     * 고른 폴더의 권한을 재부팅 뒤에도 유지한다. 돌려준 값을 설정에 넣는다. 설정을 저장하면 코어가 바로
     * 노트를 쓰므로, 설정의 흐름을 기다리지 않고 여기서 먼저 폴더를 바꾼다.
     */
    fun persist(uri: Uri): String {
        resolver.takePersistableUriPermission(uri, ACCESS)
        // 옛 폴더의 권한은 놓는다. 앱마다 가질 수 있는 수가 정해져 있다.
        resolver.persistedUriPermissions
            .filter { it.uri != uri }
            .forEach { resolver.releasePersistableUriPermission(it.uri, ACCESS) }
        return uri.toString().also(::use)
    }

    /** 화면에 보일 폴더 이름. 닿을 수 없으면 null. */
    fun displayName(folder: String): String? = runCatching {
        val uri = Uri.parse(folder)
        val document = DocumentsContract.buildDocumentUriUsingTree(uri, DocumentsContract.getTreeDocumentId(uri))
        resolver.query(document, arrayOf(Document.COLUMN_DISPLAY_NAME), null, null, null)
            ?.use { if (it.moveToFirst()) it.getString(0) else null }
    }.getOrNull()

    @Synchronized
    override fun read(path: String): ByteArray? = access {
        val document = find(path) ?: return@access null
        try {
            resolver.openInputStream(document)?.use { it.readBytes() }
        } catch (_: FileNotFoundException) {
            null
        }
    }

    @Synchronized
    override fun write(path: String, bytes: ByteArray) = access {
        val name = path.substringAfterLast('/')
        val existing = find(path)
        val document = existing ?: run {
            val parent = folder(path.substringBeforeLast('/', ""), create = true)!!
            // `text/markdown`을 모르는 저장소는 이름 뒤에 .txt를 붙인다.
            create(parent, "application/octet-stream", name)
        }
        try {
            // "wt"는 옛 내용이 더 길어도 꼬리를 남기지 않는다.
            val out = resolver.openOutputStream(document, "wt") ?: throw IOException("no stream")
            out.use { it.write(bytes) }
        } catch (e: IOException) {
            // 새 파일은 지워 다음 시도가 처음부터 쓰게 한다. 있던 파일은 다시 써 본다.
            if (existing == null) {
                try {
                    DocumentsContract.deleteDocument(resolver, document)
                } catch (_: Exception) {
                    // 처음 실패를 알리는 것이 먼저다.
                }
            }
            throw e
        }
    }

    @Synchronized
    override fun delete(path: String): Unit = access {
        find(path)?.let { DocumentsContract.deleteDocument(resolver, it) }
    }

    private fun root(): Uri = tree ?: throw PlatformFailure.AccessLost("no folder")

    private fun document(id: String): Uri = DocumentsContract.buildDocumentUriUsingTree(root(), id)

    private fun find(path: String): Uri? {
        val parent = folder(path.substringBeforeLast('/', ""), create = false) ?: return null
        return child(parent, path.substringAfterLast('/'), folder = false)?.let(::document)
    }

    /** 폴더의 문서 ID. */
    private fun folder(path: String, create: Boolean): String? {
        if (path.isEmpty()) return DocumentsContract.getTreeDocumentId(root())
        folders[path]?.let { id -> if (exists(id)) return id }
        val parent = folder(path.substringBeforeLast('/', ""), create) ?: return null
        val name = path.substringAfterLast('/')
        val id = child(parent, name, folder = true)
            ?: if (create) DocumentsContract.getDocumentId(create(parent, Document.MIME_TYPE_DIR, name)) else return null
        folders[path] = id
        return id
    }

    private fun exists(id: String): Boolean = try {
        resolver.query(document(id), arrayOf(Document.COLUMN_DOCUMENT_ID), null, null, null)
            ?.use { it.moveToFirst() } ?: false
    } catch (_: IllegalArgumentException) {
        false
    } catch (_: FileNotFoundException) {
        false
    }

    private fun child(parent: String, name: String, folder: Boolean): String? {
        val children = DocumentsContract.buildChildDocumentsUriUsingTree(root(), parent)
        val columns = arrayOf(Document.COLUMN_DOCUMENT_ID, Document.COLUMN_DISPLAY_NAME, Document.COLUMN_MIME_TYPE)
        val cursor = resolver.query(children, columns, null, null, null) ?: throw IOException("no cursor")
        cursor.use {
            while (it.moveToNext()) {
                val isFolder = it.getString(2) == Document.MIME_TYPE_DIR
                if (isFolder == folder && it.getString(1) == name) return it.getString(0)
            }
        }
        return null
    }

    private fun create(parent: String, type: String, name: String): Uri =
        DocumentsContract.createDocument(resolver, document(parent), type, name)
            ?: throw IOException("could not create a document")

    /** 권한이 사라진 것과 잠깐의 실패를 나눈다. */
    private fun <T> access(block: () -> T): T = try {
        val root = root()
        if (resolver.persistedUriPermissions.none { it.uri == root && it.isWritePermission }) {
            throw PlatformFailure.AccessLost("permission revoked")
        }
        if (!exists(DocumentsContract.getTreeDocumentId(root))) throw PlatformFailure.AccessLost("folder is gone")
        block()
    } catch (e: SecurityException) {
        throw PlatformFailure.AccessLost(e.javaClass.simpleName)
    } catch (e: IOException) {
        throw PlatformFailure.Failed(e.javaClass.simpleName)
    } catch (e: IllegalArgumentException) {
        throw PlatformFailure.Failed(e.javaClass.simpleName)
    } catch (e: IllegalStateException) {
        throw PlatformFailure.Failed(e.javaClass.simpleName)
    }

    private companion object {
        const val ACCESS = Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION
    }
}
