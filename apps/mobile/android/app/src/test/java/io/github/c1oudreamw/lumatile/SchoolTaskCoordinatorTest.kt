package io.github.c1oudreamw.lumatile

import java.util.concurrent.atomic.AtomicBoolean
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class SchoolTaskCoordinatorTest {
    @After
    fun tearDown() {
        SchoolTaskCoordinator.resetForTest()
    }

    @Test
    fun enforcesSingleTaskMutualExclusionAcrossAllThreeTypes() {
        val grade = SchoolTaskCoordinator.tryAcquire(SchoolTaskType.GRADE, "task-grade")
        assertNotNull(grade)
        assertTrue(SchoolTaskCoordinator.isBusy())
        assertTrue(SchoolTaskCoordinator.isBusyWith(SchoolTaskType.GRADE))
        assertFalse(SchoolTaskCoordinator.isBusyWith(SchoolTaskType.SCHEDULE))

        // 并发申请课表或学分任务必须被拒绝
        assertNull(SchoolTaskCoordinator.tryAcquire(SchoolTaskType.SCHEDULE, "task-schedule"))
        assertNull(SchoolTaskCoordinator.tryAcquire(SchoolTaskType.CREDIT, "task-credit"))

        // 不匹配的 taskId 不得释放或取消现有任务
        SchoolTaskCoordinator.release("other-task")
        assertTrue(SchoolTaskCoordinator.isBusy())
        assertFalse(SchoolTaskCoordinator.cancel(taskId = "other-task"))
        assertFalse(SchoolTaskCoordinator.cancel(type = SchoolTaskType.SCHEDULE))

        // 取消触发回调
        val cancelled = AtomicBoolean(false)
        grade!!.cancelHandle.onCancel { cancelled.set(true) }
        assertTrue(SchoolTaskCoordinator.cancel(taskId = "task-grade"))
        assertTrue(cancelled.get())
        assertTrue(grade.cancelHandle.isCancelled())

        // 释放后其他任务可正常获取
        SchoolTaskCoordinator.release("task-grade")
        assertFalse(SchoolTaskCoordinator.isBusy())
        val credit = SchoolTaskCoordinator.tryAcquire(SchoolTaskType.CREDIT, "task-credit")
        assertNotNull(credit)
        assertTrue(SchoolTaskCoordinator.isBusyWith(SchoolTaskType.CREDIT))
    }

    @Test
    fun loginCallbackCanOnlyBeConsumedOnce() {
        val calls = mutableListOf<LoginOutcome>()
        SchoolTaskCoordinator.registerLoginCallback("req-1") { calls.add(it) }

        assertTrue(SchoolTaskCoordinator.completeLogin("req-1", LoginOutcome(succeeded = true)))
        assertFalse(SchoolTaskCoordinator.completeLogin("req-1", LoginOutcome(succeeded = false)))
        assertFalse(SchoolTaskCoordinator.cancelLogin("req-1"))
        assertEquals(1, calls.size)
        assertTrue(calls[0].succeeded)
    }
}
