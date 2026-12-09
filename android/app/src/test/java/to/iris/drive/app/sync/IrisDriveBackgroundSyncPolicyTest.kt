package to.iris.drive.app.sync

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import to.iris.drive.app.core.AppState
import to.iris.drive.app.core.SyncState

class IrisDriveBackgroundSyncPolicyTest {
    @Test
    fun backgroundSyncIsScheduledForLinkedRunningProfiles() {
        val state = AppState(
            isSetupComplete = true,
            sync = SyncState(running = true),
        )

        assertTrue(BackgroundSyncPolicy.shouldSchedule(state))
        assertEquals(BackgroundSyncAction.RestartSync, BackgroundSyncPolicy.actionFor(state))
    }

    @Test
    fun backgroundSyncKeepsPendingAppKeyLinkRequestsMoving() {
        val state = AppState(
            isAwaitingApproval = true,
            sync = SyncState(running = true),
        )

        assertTrue(BackgroundSyncPolicy.shouldSchedule(state))
        assertEquals(BackgroundSyncAction.RefreshOnly, BackgroundSyncPolicy.actionFor(state))
    }

    @Test
    fun pausedProfilesKeepPresenceRefreshesScheduledButRevokedProfilesDoNot() {
        val paused = AppState(
            isSetupComplete = true,
            sync = SyncState(running = false),
        )
        val revoked = AppState(
            isSetupComplete = true,
            isRevoked = true,
            sync = SyncState(running = true),
        )

        assertTrue(BackgroundSyncPolicy.shouldSchedule(paused))
        assertEquals(BackgroundSyncAction.RefreshOnly, BackgroundSyncPolicy.actionFor(paused))
        assertFalse(BackgroundSyncPolicy.shouldSchedule(revoked))
        assertEquals(BackgroundSyncAction.None, BackgroundSyncPolicy.actionFor(revoked))
    }

    @Test
    fun androidCalendarSyncKeepsPeriodicJobsScheduledForPausedLinkedProfiles() {
        val state = AppState(
            isSetupComplete = true,
            sync = SyncState(running = false),
        )

        assertTrue(BackgroundSyncPolicy.shouldSchedule(state))
        assertTrue(BackgroundSyncPolicy.shouldSchedule(state, androidCalendarSyncActive = true))
        assertEquals(BackgroundSyncAction.RefreshOnly, BackgroundSyncPolicy.actionFor(state))
    }

    @Test
    fun androidCalendarSyncDoesNotScheduleRevokedProfiles() {
        val state = AppState(
            isSetupComplete = true,
            isRevoked = true,
            sync = SyncState(running = false),
        )

        assertFalse(BackgroundSyncPolicy.shouldSchedule(state, androidCalendarSyncActive = true))
    }

    @Test
    fun scheduleGuardSkipsDuplicateScheduleAttemptsInsideGuardWindow() {
        val lastScheduledAtMs = 10_000L

        assertFalse(
            BackgroundSyncScheduleGuard.shouldAttemptSchedule(
                pending = false,
                desired = true,
                nowMs = lastScheduledAtMs + BackgroundSyncScheduleGuard.RESCHEDULE_GUARD_MS - 1,
                lastScheduledAtMs = lastScheduledAtMs,
            ),
        )
    }

    @Test
    fun scheduleGuardAllowsRecoveryAfterGuardWindowOrClockReset() {
        val lastScheduledAtMs = 10_000L

        assertTrue(
            BackgroundSyncScheduleGuard.shouldAttemptSchedule(
                pending = false,
                desired = true,
                nowMs = lastScheduledAtMs + BackgroundSyncScheduleGuard.RESCHEDULE_GUARD_MS,
                lastScheduledAtMs = lastScheduledAtMs,
            ),
        )
        assertTrue(
            BackgroundSyncScheduleGuard.shouldAttemptSchedule(
                pending = false,
                desired = true,
                nowMs = 1L,
                lastScheduledAtMs = lastScheduledAtMs,
            ),
        )
    }

    @Test
    fun scheduleGuardTrustsPendingJobsAndAllowsFirstSchedule() {
        assertFalse(
            BackgroundSyncScheduleGuard.shouldAttemptSchedule(
                pending = true,
                desired = true,
                nowMs = 20_000L,
                lastScheduledAtMs = 0L,
            ),
        )
        assertTrue(
            BackgroundSyncScheduleGuard.shouldAttemptSchedule(
                pending = false,
                desired = false,
                nowMs = 20_000L,
                lastScheduledAtMs = 0L,
            ),
        )
    }

    @Test
    fun backgroundSyncStepUsesProfilePrecheckBeforeRestartSync() {
        val calls = mutableListOf<String>()
        val precheckState = AppState(
            isSetupComplete = true,
            sync = SyncState(running = true),
        )
        val syncedState = AppState(
            isSetupComplete = true,
            sync = SyncState(running = true, status = "synced"),
        )

        val result = NativeSyncSession.runBackgroundSyncStep(
            refreshProfile = {
                calls.add("refresh_profile")
                precheckState
            },
            restartSync = {
                calls.add("restart_sync")
                syncedState
            },
        )

        assertEquals(listOf("refresh_profile", "restart_sync"), calls)
        assertEquals(syncedState, result)
    }

    @Test
    fun backgroundSyncStepSkipsRestartSyncWhenPausedOrAwaiting() {
        val calls = mutableListOf<String>()
        val pausedState = AppState(
            isSetupComplete = true,
            sync = SyncState(running = false),
        )

        val result = NativeSyncSession.runBackgroundSyncStep(
            refreshProfile = {
                calls.add("refresh_profile")
                pausedState
            },
            restartSync = {
                calls.add("restart_sync")
                pausedState
            },
        )

        assertEquals(listOf("refresh_profile"), calls)
        assertEquals(pausedState, result)
    }
}
