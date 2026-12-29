package io.github.c1oudreamw.lumatile

import java.net.HttpURLConnection
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicReference

internal enum class SchoolTaskType {
    GRADE,
    SCHEDULE,
    CREDIT,
}

/**
 * 统一的任务取消句柄。
 * 支持在任意线程安全取消，并通过独立守护线程断开活动的 `HttpURLConnection`
 * 以避免主线程触发 `NetworkOnMainThreadException`。
 */
internal class CancelHandle {
    private val cancelled = AtomicBoolean(false)
    private val activeConnection = AtomicReference<HttpURLConnection?>(null)
    private val listeners = CopyOnWriteArrayList<() -> Unit>()

    fun isCancelled(): Boolean = cancelled.get()

    fun attachConnection(connection: HttpURLConnection) {
        activeConnection.set(connection)
        if (cancelled.get()) {
            disconnectAsync(connection)
        }
    }

    fun detachConnection(connection: HttpURLConnection) {
        activeConnection.compareAndSet(connection, null)
    }

    fun onCancel(listener: () -> Unit) {
        listeners.add(listener)
        if (cancelled.get()) {
            listener.invoke()
        }
    }

    fun cancel() {
        if (!cancelled.compareAndSet(false, true)) return
        activeConnection.getAndSet(null)?.let(::disconnectAsync)
        for (listener in listeners) {
            runCatching { listener.invoke() }
        }
    }

    private fun disconnectAsync(connection: HttpURLConnection) {
        Thread({
            runCatching { connection.disconnect() }
        }, "lumatile-cancel-disconnect").apply {
            isDaemon = true
            start()
        }
    }
}

internal data class ActiveSchoolTask(
    val taskId: String,
    val type: SchoolTaskType,
    val cancelHandle: CancelHandle = CancelHandle(),
)

internal data class LoginOutcome(
    val succeeded: Boolean,
    val jar: CookieJar? = null,
    val errorMessage: String? = null,
)

/**
 * 跨分项成绩、课表导入、学分统计三项教务插件的全局单任务互斥协调器，
 * 同时负责独立登录页（`SchoolLoginActivity`）的进程内一次性回调与内存 Cookie 交接，
 * 避免通过 Intent Extras 传递敏感凭据。
 */
internal object SchoolTaskCoordinator {
    private val lock = Any()
    private var active: ActiveSchoolTask? = null
    private val loginCallbacks = HashMap<String, (LoginOutcome) -> Unit>()

    fun tryAcquire(type: SchoolTaskType, taskId: String): ActiveSchoolTask? = synchronized(lock) {
        if (active != null) return null
        val created = ActiveSchoolTask(taskId, type)
        active = created
        created
    }

    fun current(): ActiveSchoolTask? = synchronized(lock) { active }

    fun isBusy(): Boolean = synchronized(lock) { active != null }

    fun isBusyWith(type: SchoolTaskType): Boolean = synchronized(lock) { active?.type == type }

    fun release(taskId: String) = synchronized(lock) {
        if (active?.taskId == taskId) {
            active = null
        }
    }

    fun cancel(taskId: String? = null, type: SchoolTaskType? = null): Boolean {
        val target = synchronized(lock) {
            val current = active ?: return false
            if (taskId != null && current.taskId != taskId) return false
            if (type != null && current.type != type) return false
            current
        }
        target.cancelHandle.cancel()
        return true
    }

    fun registerLoginCallback(requestId: String, callback: (LoginOutcome) -> Unit) {
        synchronized(lock) {
            loginCallbacks[requestId] = callback
        }
    }

    fun completeLogin(requestId: String, outcome: LoginOutcome): Boolean {
        val callback = synchronized(lock) { loginCallbacks.remove(requestId) } ?: return false
        callback.invoke(outcome)
        return true
    }

    fun cancelLogin(requestId: String): Boolean =
        completeLogin(requestId, LoginOutcome(succeeded = false))

    internal fun resetForTest() {
        synchronized(lock) {
            active = null
            loginCallbacks.clear()
        }
    }
}
