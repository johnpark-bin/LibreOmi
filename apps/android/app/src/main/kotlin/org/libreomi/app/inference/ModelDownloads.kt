package org.libreomi.app.inference

import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import androidx.core.app.NotificationCompat
import androidx.work.Constraints
import androidx.work.CoroutineWorker
import androidx.work.ExistingWorkPolicy
import androidx.work.ForegroundInfo
import androidx.work.NetworkType
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import androidx.work.workDataOf
import java.io.File
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.libreomi.app.App
import org.libreomi.app.MainActivity
import org.libreomi.app.R

/** 내려받은 모델이 있는 곳. */
internal fun modelRoot(context: Context): File = context.filesDir.resolve("models")

/** 내려받기는 WorkManager가 맡는다. 화면이나 프로세스가 사라져도, 네트워크가 끊겨도 돌아와 잇는다. */
class ModelDownloads(
    private val context: Context,
    private val scope: CoroutineScope,
    /** 모델이 없어 멈춘 작업을 다시 하게 한다. */
    private val onInstalled: () -> Unit,
) : ModelManager {
    private val store = ModelStore(modelRoot(context), DOWNLOAD_CATALOG)
    private val work get() = WorkManager.getInstance(context)

    override val models = CATALOG.map { it.info }
    override val tinyAsrPacks = TINYASR_CATALOG.map { it.info }
    override val diarizationModels = DIARIZATION_CATALOG.map { it.info }
    override val states = store.states
    override val orphans = store.orphans

    init {
        scope.launch {
            store.restore(
                DOWNLOAD_CATALOG.map { it.id }.filterTo(mutableSetOf()) { id ->
                    work.getWorkInfosForUniqueWorkFlow(workName(id)).first().any { !it.state.isFinished }
                },
            )
        }
    }

    override fun download(id: String) {
        when (store.state(id)) {
            null, is ModelState.Downloading, ModelState.Installing, ModelState.Ready -> return
            ModelState.Missing, is ModelState.Failed -> store.queued(id)
        }
        val request = OneTimeWorkRequestBuilder<ModelDownloadWorker>()
            .setInputData(workDataOf(KEY_ID to id))
            .setConstraints(Constraints(requiredNetworkType = NetworkType.CONNECTED))
            .build()
        work.enqueueUniqueWork(workName(id), ExistingWorkPolicy.REPLACE, request)
    }

    override fun cancel(id: String) {
        if (store.state(id) == null) return
        work.cancelUniqueWork(workName(id))
        scope.launch { store.discard(id) }
    }

    override fun delete(id: String) {
        if (store.state(id) != null) work.cancelUniqueWork(workName(id)) else if (id !in store.orphans.value) return
        scope.launch { store.delete(id) }
    }

    internal suspend fun run(id: String): Boolean {
        val ready = store.install(id) == ModelState.Ready
        if (ready) onInstalled()
        return ready
    }

    private fun workName(id: String) = "model-$id"
}

private const val KEY_ID = "id"
private const val CHANNEL = "model_download"

class ModelDownloadWorker(context: Context, params: WorkerParameters) : CoroutineWorker(context, params) {
    private val model = DOWNLOAD_CATALOG.find { it.id == inputData.getString(KEY_ID) }

    override suspend fun doWork(): Result = coroutineScope {
        val id = model?.id ?: return@coroutineScope Result.failure()
        // WorkManager는 App.onCreate보다 먼저 작업을 시작할 수 있다. 메인 스레드의 차례가 오면 그래프가 있다.
        val downloads = withContext(Dispatchers.Main) { (applicationContext as App).graph.models as ModelDownloads }
        val notify = launch {
            downloads.states.map { percent(it[id]) }.distinctUntilChanged().collect { percent ->
                try {
                    setForeground(foreground(percent))
                } catch (_: IllegalStateException) {
                    // 앱이 뒤에 있을 때 다시 시작되면 허용되지 않는다. 시간 제한에 걸리면 WorkManager가 다시 잇는다.
                }
            }
        }
        val ready = downloads.run(id)
        notify.cancel()
        if (ready) Result.success() else Result.failure()
    }

    override suspend fun getForegroundInfo() = foreground(null)

    private fun percent(state: ModelState?) =
        (state as? ModelState.Downloading)?.let { (it.received * 100 / it.total).toInt() }

    /** `percent`가 없으면 끝을 모르는 진행 표시다. */
    private fun foreground(percent: Int?): ForegroundInfo {
        val context = applicationContext
        context.getSystemService(NotificationManager::class.java).createNotificationChannel(
            NotificationChannel(CHANNEL, context.getString(R.string.model_download_channel), NotificationManager.IMPORTANCE_LOW),
        )
        val open = PendingIntent.getActivity(
            context, 0, Intent(context, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE,
        )
        val notification = NotificationCompat.Builder(context, CHANNEL)
            .setSmallIcon(R.drawable.ic_mic)
            .setContentTitle(context.getString(R.string.model_download_title, model?.name.orEmpty()))
            .setProgress(100, percent ?: 0, percent == null)
            .setContentIntent(open)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .build()
        val notificationId = NOTIFICATION_BASE + DOWNLOAD_CATALOG.indexOf(model)
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            ForegroundInfo(notificationId, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC)
        } else {
            ForegroundInfo(notificationId, notification)
        }
    }

    private companion object {
        const val NOTIFICATION_BASE = 2_400
    }
}
