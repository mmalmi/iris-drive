package to.iris.drive.app.calendar

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class IrisCalendarModelsTest {
    @Test
    fun calendarFingerprintChangesWithExportJson() {
        val first = AndroidCalendarAutoSync.calendarFingerprint("""{"calendar":{"events":[]}}""")
        val second = AndroidCalendarAutoSync.calendarFingerprint("""{"calendar":{"events":[{"id":"1"}]}}""")

        assertEquals(64, first.length)
        assertEquals(64, second.length)
        org.junit.Assert.assertNotEquals(first, second)
    }

    @Test
    fun parsesCalendarExportAndBuildsAndroidEventDrafts() {
        val snapshot = parseIrisCalendarExportJson(
            """
            {
              "calendar": {
                "calendarId": "calendar-1",
                "title": "Work",
                "ownerNpub": "npub1owner",
                "timezone": "Europe/Helsinki",
                "events": [{
                  "id": "event-1",
                  "title": "Planning",
                  "start": "2026-06-23T09:00:00.000Z",
                  "end": "2026-06-23T10:30:00.000Z",
                  "allDay": false,
                  "location": "Helsinki",
                  "notes": "Bring agenda",
                  "recurrence": {"frequency": "weekly", "interval": 2, "until": "2026-08-01"}
                }]
              },
              "error": ""
            }
            """.trimIndent(),
        )

        assertEquals("Work", snapshot.title)
        assertEquals("Europe/Helsinki", snapshot.timezone)
        assertEquals("Planning", snapshot.events.single().title)

        val draft = androidCalendarEventDrafts(snapshot).single()
        assertEquals("event-1", draft.syncId)
        assertEquals("Planning", draft.title)
        assertEquals(1_782_205_200_000L, draft.startMillis)
        assertEquals(1_782_210_600_000L, draft.endMillis)
        assertEquals("Europe/Helsinki", draft.timezone)
        assertEquals("FREQ=WEEKLY;INTERVAL=2;UNTIL=20260801", draft.rrule)
        assertEquals("PT5400S", draft.duration)
    }

    @Test
    fun allDayEventsUseUtcDateBounds() {
        val snapshot = IrisCalendarSnapshot(
            calendarId = "calendar-1",
            title = "Calendar",
            ownerNpub = "npub1owner",
            timezone = "Europe/Helsinki",
            events = listOf(
                IrisCalendarEvent(
                    id = "all-day",
                    title = "Holiday",
                    start = "2026-06-23T00:00:00.000Z",
                    end = "2026-06-24T00:00:00.000Z",
                    allDay = true,
                    location = "",
                    notes = "",
                    recurrence = null,
                ),
            ),
        )

        val draft = androidCalendarEventDrafts(snapshot).single()

        assertEquals(true, draft.allDay)
        assertEquals("UTC", draft.timezone)
        assertEquals(1_782_172_800_000L, draft.startMillis)
        assertEquals(1_782_259_200_000L, draft.endMillis)
        assertNull(draft.rrule)
        assertNull(draft.duration)
    }

    @Test(expected = IllegalStateException::class)
    fun nativeExportErrorsAreSurfaced() {
        parseIrisCalendarExportJson("""{"error":"calendar unavailable"}""")
    }

    @Test
    fun ignoresMalformedDatesAndUnsafeRRuleUntilValues() {
        val snapshot = IrisCalendarSnapshot(
            calendarId = "calendar-1",
            title = "Calendar",
            ownerNpub = "npub1owner",
            timezone = "UTC",
            events = listOf(
                IrisCalendarEvent(
                    id = "bad-date",
                    title = "Broken",
                    start = "not-a-date-at-all",
                    end = "also-bad",
                    allDay = true,
                    location = "",
                    notes = "",
                    recurrence = null,
                ),
                IrisCalendarEvent(
                    id = "injected-until",
                    title = "Safe",
                    start = "2026-06-23T09:00:00.000Z",
                    end = "2026-06-23T10:00:00.000Z",
                    allDay = false,
                    location = "",
                    notes = "",
                    recurrence = IrisCalendarRecurrence("daily", 500, "2026-08-01;COUNT=1"),
                ),
            ),
        )

        val drafts = androidCalendarEventDrafts(snapshot)
        assertEquals(1, drafts.size)
        assertEquals("injected-until", drafts.single().syncId)
        assertEquals("FREQ=DAILY;INTERVAL=99", drafts.single().rrule)
    }
}
