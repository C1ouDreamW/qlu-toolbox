package io.github.c1oudreamw.lumatile

import io.github.c1oudreamw.lumatile.ScheduleWidgetData.DaySource
import io.github.c1oudreamw.lumatile.ScheduleWidgetData.ManualDateOverride
import io.github.c1oudreamw.lumatile.ScheduleWidgetData.RemoteCalendar
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File
import java.time.LocalDate
import java.time.LocalTime

class ScheduleWidgetDataTest {
    @get:Rule val temp = TemporaryFolder()

    @Test
    fun removingLastMakeupRestoresSourceWithoutAStoredNoClassDate() {
        val source = LocalDate.parse("2026-09-07")
        val target = LocalDate.parse("2026-09-20")
        val original = schedule(courses = listOf(course(meetings = listOf(meeting(weekday = 1)))))
        val moved = original.copy(dateOverrides = listOf(ManualDateOverride("2026-09-20", "2026-09-07"), ManualDateOverride("2026-09-27", "2026-09-07")))
        assertEquals(0, ScheduleWidgetData.classesOn(moved, source).size)
        assertEquals(1, ScheduleWidgetData.classesOn(moved, target).size)
        assertEquals(0, ScheduleWidgetData.classesOn(moved.copy(dateOverrides = moved.dateOverrides.drop(1)), source).size)
        assertEquals(1, ScheduleWidgetData.classesOn(moved.copy(dateOverrides = emptyList()), source).size)
        assertEquals(0, ScheduleWidgetData.classesOn(moved, target, LocalTime.parse("16:50")).size)
    }

    @Test
    fun removingMakeupKeepsManualNoClassDate() {
        val original = schedule(
            courses = listOf(course(meetings = listOf(meeting(weekday = 1)))),
            noClassDates = setOf("2026-09-07"),
        )
        val moved = original.copy(dateOverrides = listOf(ManualDateOverride("2026-09-20", "2026-09-07")))
        assertEquals(1, ScheduleWidgetData.classesOn(moved, LocalDate.parse("2026-09-20")).size)
        assertEquals(0, ScheduleWidgetData.classesOn(moved.copy(dateOverrides = emptyList()), LocalDate.parse("2026-09-07")).size)
    }

    private val periodStarts = listOf(
        "08:30", "09:20", "10:25", "11:15", "13:30", "14:20", "15:20", "16:05", "17:50", "18:35", "19:30",
    )
    private val periodEnds = listOf(
        "09:15", "10:05", "11:10", "12:00", "14:15", "15:05", "16:05", "16:50", "18:35", "19:20", "20:15",
    )

    private fun schedule(
        courses: List<ScheduleWidgetData.WidgetCourse>,
        startDate: String = "2026-09-07",
        totalWeeks: Int = 19,
        noClassDates: Set<String> = emptySet(),
    ) = ScheduleWidgetData.ParsedSchedule(
        startDate = LocalDate.parse(startDate),
        totalWeeks = totalWeeks,
        periodStarts = periodStarts,
        periodEnds = periodEnds,
        noClassDates = noClassDates,
        courses = courses,
    )

    private fun course(
        name: String = "计算方法",
        color: String = "#4F86C6",
        meetings: List<ScheduleWidgetData.WidgetMeeting> = emptyList(),
    ) = ScheduleWidgetData.WidgetCourse(name, color, meetings)

    private fun meeting(
        weeks: Set<Int> = setOf(1),
        weekday: Int? = 4,
        startPeriod: Int? = 7,
        endPeriod: Int? = 8,
        location: String = "长清校区2号公教楼307",
    ) = ScheduleWidgetData.WidgetMeeting(weeks, weekday, startPeriod, endPeriod, location)

    // 与 academic-core 校历单测使用同一组合成日期。补课明确排第 2 周周四，
    // 而原日期是第 1 周周一，不能用原日期推算周次或星期。
    private val remoteJson = """
        {
          "holidays": [
            {"startDate":"2026-09-10","endDate":"2026-09-10","name":"测试假期"},
            {"startDate":"2026-09-11","endDate":"2026-09-11","name":"测试纪念日","suspendClasses":false}
          ],
          "adjustments": [
            {"date":"2026-09-20","label":"测试补课","sourceDate":"2026-09-07","sourceWeek":2,"actsAsWeekday":4}
          ]
        }
    """.trimIndent()
    private val source = LocalDate.parse("2026-09-07")
    private val holiday = LocalDate.parse("2026-09-10")
    private val festival = LocalDate.parse("2026-09-11")
    private val target = LocalDate.parse("2026-09-20")
    private val calendar = requireNotNull(ScheduleWidgetData.parseRemoteCalendar(remoteJson))

    private fun calendarSchedule() = schedule(listOf(
        course("原日课", meetings = listOf(meeting(weekday = 1))),
        course("停课日原安排", meetings = listOf(meeting(weekday = 4))),
        course("纪念日课程", meetings = listOf(meeting(weekday = 5))),
        course("上午补课", meetings = listOf(meeting(weeks = setOf(2), startPeriod = 1, endPeriod = 2))),
        course("下午补课", meetings = listOf(meeting(weeks = setOf(2)))),
        course("本周周日课程", meetings = listOf(meeting(weeks = setOf(2), weekday = 7))),
    ))

    @Test
    fun officialCalendarSuspendsHolidaysAndMovedSourcesButKeepsWorkingHolidays() {
        val schedule = calendarSchedule()
        fun names(date: LocalDate) = ScheduleWidgetData.classesOn(schedule, date, remoteCalendar = calendar).map { it.courseName }
        assertEquals(emptyList<String>(), names(holiday))
        assertEquals(listOf("纪念日课程"), names(festival))
        assertEquals(emptyList<String>(), names(source))
        assertEquals(listOf("上午补课", "下午补课"), names(target))
    }

    @Test
    fun manualOverridesAndStopsTakePrecedenceAndRestoreTheRemoteSource() {
        val schedule = calendarSchedule().copy(noClassDates = setOf(target.toString()))
        fun sourceOn(book: ScheduleWidgetData.ParsedSchedule, date: LocalDate) = ScheduleWidgetData.resolveDaySource(book, date, calendar)
        assertNull(sourceOn(schedule, target))
        assertEquals(DaySource(1, 1), sourceOn(schedule, source))
        val manual = schedule.copy(dateOverrides = listOf(ManualDateOverride(target.toString(), festival.toString())))
        assertEquals(DaySource(1, 5), sourceOn(manual, target))
        assertNull(sourceOn(manual, festival))
        assertEquals(DaySource(1, 1), sourceOn(manual, source))
        val movedAgain = schedule.copy(noClassDates = emptySet(), dateOverrides = listOf(ManualDateOverride(holiday.toString(), target.toString())))
        assertEquals(DaySource(2, 7), sourceOn(movedAgain, holiday))
        assertNull(sourceOn(movedAgain, target))
        assertEquals(DaySource(1, 1), sourceOn(movedAgain, source))
    }

    @Test
    fun togglesRemoteRulesPerDateOrForTheWholeBook() {
        val schedule = calendarSchedule()
        fun sourceOn(book: ScheduleWidgetData.ParsedSchedule, date: LocalDate) = ScheduleWidgetData.resolveDaySource(book, date, calendar)
        val ignoredTarget = schedule.copy(ignoredCalendarDates = setOf(target.toString()))
        assertEquals(DaySource(2, 7), sourceOn(ignoredTarget, target))
        assertEquals(DaySource(1, 1), sourceOn(ignoredTarget, source))
        val ignoredSource = schedule.copy(ignoredCalendarDates = setOf(source.toString(), holiday.toString()))
        assertEquals(DaySource(2, 4), sourceOn(ignoredSource, target))
        assertEquals(DaySource(1, 1), sourceOn(ignoredSource, source))
        assertEquals(DaySource(1, 4), sourceOn(ignoredSource, holiday))
        assertNull(sourceOn(schedule, source))
        val disabled = schedule.copy(followRemoteCalendar = false, noClassDates = setOf(festival.toString()))
        assertEquals(DaySource(2, 7), sourceOn(disabled, target))
        assertEquals(DaySource(1, 1), sourceOn(disabled, source))
        assertEquals(DaySource(1, 4), sourceOn(disabled, holiday))
        assertNull(sourceOn(disabled, festival))
    }

    @Test
    fun loadsOldSchedulesAndOptionalCalendarPreferences() {
        val old = """{"schemaVersion":1,"startDate":"2026-09-07","totalWeeks":19,"periods":[],"courses":[]}"""
        requireNotNull(ScheduleWidgetData.parseSchedule(old)).let {
            assertEquals(true, it.followRemoteCalendar)
            assertEquals(emptySet<String>(), it.ignoredCalendarDates)
        }
        val withPreferences = old.dropLast(1) + ""","followRemoteCalendar":false,"ignoredCalendarDates":["2026-09-10","2026-09-20"]}"""
        requireNotNull(ScheduleWidgetData.parseSchedule(withPreferences)).let {
            assertEquals(false, it.followRemoteCalendar)
            assertEquals(setOf("2026-09-10", "2026-09-20"), it.ignoredCalendarDates)
        }
        val duplicates = old.dropLast(1) + ""","dateOverrides":[
            {"date":"2026-09-20","sourceDate":"2026-09-07"},
            {"date":"2026-09-20","sourceDate":"2026-09-11"}
        ]}"""
        val legacy = requireNotNull(ScheduleWidgetData.parseSchedule(duplicates))
        assertEquals(DaySource(1, 1), ScheduleWidgetData.resolveDaySource(legacy, target, calendar))
        assertNull(ScheduleWidgetData.resolveDaySource(legacy, festival, calendar))
    }

    @Test
    fun loadsOnlyValidBoundedCalendarFilesAndDegradesToEmpty() {
        val file = File(temp.root, ScheduleWidgetData.REMOTE_CALENDAR_FILE)
        assertEquals(RemoteCalendar(), ScheduleWidgetData.loadRemoteCalendar(file))
        file.writeText(remoteJson)
        assertEquals(calendar, ScheduleWidgetData.loadRemoteCalendar(file))
        for (broken in listOf("{", "{}", remoteJson.replace("2026-09-10", "2026-02-30"),
            remoteJson.replace("\"sourceWeek\":2", "\"sourceWeek\":\"2\""), remoteJson.replace("\"actsAsWeekday\":4", "\"actsAsWeekday\":8"),
            remoteJson.replace("\"suspendClasses\":false", "\"suspendClasses\":\"false\""), remoteJson.replace("2026-09-20", "2026-09-10")
        )) {
            file.writeText(broken)
            assertEquals(RemoteCalendar(), ScheduleWidgetData.loadRemoteCalendar(file))
        }
        file.writeBytes(byteArrayOf(0xC3.toByte(), 0x28))
        assertEquals(RemoteCalendar(), ScheduleWidgetData.loadRemoteCalendar(file))
        file.writeText("字".repeat(ScheduleWidgetData.MAX_REMOTE_CALENDAR_BYTES / 3 + 1))
        assertEquals(RemoteCalendar(), ScheduleWidgetData.loadRemoteCalendar(file))
        val largeWeek = remoteJson.replace("\"sourceWeek\":2", "\"sourceWeek\":9007199254740991")
        assertEquals(9_007_199_254_740_991L, ScheduleWidgetData.parseRemoteCalendar(largeWeek)?.adjustments?.single()?.sourceWeek)
    }

    @Test
    fun computesWeeksFromMondayAlignedStartDate() {
        val start = LocalDate.parse("2026-09-07")
        assertEquals(1, ScheduleWidgetData.weekForDate(start, LocalDate.parse("2026-09-07")))
        assertEquals(1, ScheduleWidgetData.weekForDate(start, LocalDate.parse("2026-09-13")))
        assertEquals(2, ScheduleWidgetData.weekForDate(start, LocalDate.parse("2026-09-14")))
        assertEquals(0, ScheduleWidgetData.weekForDate(start, LocalDate.parse("2026-09-06")))
    }

    @Test
    fun alignsMidWeekSemesterStartToMonday() {
        // 2026-09-12 是周六，所属周的周一为 09-07，即第 1 周从 09-07 算起
        val start = LocalDate.parse("2026-09-12")
        assertEquals(1, ScheduleWidgetData.weekForDate(start, LocalDate.parse("2026-09-07")))
        assertEquals(1, ScheduleWidgetData.weekForDate(start, LocalDate.parse("2026-09-12")))
        assertEquals(2, ScheduleWidgetData.weekForDate(start, LocalDate.parse("2026-09-14")))
    }

    @Test
    fun listsTodayClassesWithAbbreviatedLocationAndPeriodTime() {
        val parsed = schedule(courses = listOf(course(meetings = listOf(meeting()))))
        val items = ScheduleWidgetData.classesOn(parsed, LocalDate.parse("2026-09-10"))
        assertEquals(1, items.size)
        assertEquals("计算方法", items[0].courseName)
        assertEquals("2号公教楼307", items[0].location)
        assertEquals("15:20 - 16:50", items[0].timeText)
    }

    @Test
    fun sortsClassesByStartPeriod() {
        val parsed = schedule(courses = listOf(
            course(name = "第二节课", meetings = listOf(meeting(startPeriod = 3, endPeriod = 4, location = "长清校区1号公教楼JT201"))),
            course(name = "第一节课", meetings = listOf(meeting(startPeriod = 1, endPeriod = 2, location = "长清校区1号公教楼JT105"))),
        ))
        val items = ScheduleWidgetData.classesOn(parsed, LocalDate.parse("2026-09-10"))
        assertEquals(listOf("第一节课", "第二节课"), items.map { it.courseName })
        assertEquals("1号公教楼JT105", items[0].location)
        assertEquals("1号公教楼JT201", items[1].location)
    }

    @Test
    fun keepsFullLocationForUnknownBuildings() {
        assertEquals("文科楼A301", ScheduleWidgetData.abbreviateLocation("长清校区文科楼A301"))
        assertEquals("图书馆", ScheduleWidgetData.abbreviateLocation("图书馆"))
        assertEquals("2号公教楼", ScheduleWidgetData.abbreviateLocation("长清校区2号公教楼"))
    }

    @Test
    fun abbreviatesTeachingBuildingRooms() {
        // 只去掉"长清校区"前缀，其余原样保留；JT 与非 JT 楼不合并
        assertEquals("2号公教楼307", ScheduleWidgetData.abbreviateLocation("长清校区2号公教楼307"))
        assertEquals("2号公教楼JT307", ScheduleWidgetData.abbreviateLocation("长清校区2号公教楼JT307"))
        assertEquals("12号公教楼1101", ScheduleWidgetData.abbreviateLocation("长清校区12号公教楼1101"))
        assertEquals("2号公教楼307", ScheduleWidgetData.abbreviateLocation("2号公教楼307"))
        assertEquals("1号公教楼JT304", ScheduleWidgetData.abbreviateLocation("1号公教楼JT304"))
        assertEquals("文科楼228", ScheduleWidgetData.abbreviateLocation("文科楼228"))
    }

    @Test
    fun skipsNoClassDatesAndUntimedMeetings() {
        val parsed = schedule(
            courses = listOf(course(meetings = listOf(
                meeting(),
                meeting(weekday = null, startPeriod = null, endPeriod = null, location = "待安排"),
            ))),
            noClassDates = setOf("2026-09-10"),
        )
        assertEquals(0, ScheduleWidgetData.classesOn(parsed, LocalDate.parse("2026-09-10")).size)
        assertEquals(0, ScheduleWidgetData.classesOn(parsed, LocalDate.parse("2026-09-17")).size)
    }

    @Test
    fun tomorrowCrossesWeekBoundary() {
        val parsed = schedule(courses = listOf(
            course(name = "跨周课程", meetings = listOf(meeting(weeks = setOf(2), weekday = 1, startPeriod = 1, endPeriod = 2, location = "长清校区3号公教楼502"))),
        ))
        // 09-13 是周日，明天为第 2 周周一
        val items = ScheduleWidgetData.classesOn(parsed, LocalDate.parse("2026-09-14"))
        assertEquals(1, items.size)
        assertEquals("3号公教楼502", items[0].location)
    }

    @Test
    fun filtersClassesThatAlreadyEnded() {
        val parsed = schedule(courses = listOf(
            course(name = "早课", meetings = listOf(meeting(startPeriod = 1, endPeriod = 2, location = "2号公教楼101"))),
            course(name = "晚课", meetings = listOf(meeting(startPeriod = 7, endPeriod = 8, location = "2号公教楼307"))),
        ))
        // 现在是 10:30，早课(第1-2节 08:30-10:05)已上完，晚课(第7-8节)还在后面
        val items = ScheduleWidgetData.classesOn(parsed, LocalDate.parse("2026-09-10"), LocalTime.parse("10:30"))
        assertEquals(listOf("晚课"), items.map { it.courseName })
    }

    @Test
    fun filtersAllWhenDayFinished() {
        val parsed = schedule(courses = listOf(
            course(name = "唯一课", meetings = listOf(meeting(startPeriod = 1, endPeriod = 2, location = "2号公教楼101"))),
        ))
        // 21:00 已超过最后一节课
        val items = ScheduleWidgetData.classesOn(parsed, LocalDate.parse("2026-09-10"), LocalTime.parse("21:00"))
        assertEquals(0, items.size)
    }

    @Test
    fun findsTheNextCourseEndForTheSameCalendarDaySource() {
        val schedule = calendarSchedule()
        fun next(date: LocalDate, now: String, book: ScheduleWidgetData.ParsedSchedule = schedule) =
            ScheduleWidgetData.nextRefreshTime(book, date, LocalTime.parse(now), calendar)
        assertNull(next(holiday, "08:00"))
        assertNull(next(source, "08:00"))
        assertEquals(LocalTime.parse("16:50"), next(festival, "08:00"))
        assertEquals(LocalTime.parse("10:05"), next(target, "08:00"))
        assertEquals(LocalTime.parse("10:05"), next(target, "10:04:59"))
        assertEquals(LocalTime.parse("16:50"), next(target, "10:05"))
        assertEquals(listOf("下午补课"), ScheduleWidgetData.classesOn(schedule, target, LocalTime.parse("10:05"), calendar).map { it.courseName })
        assertNull(next(target, "16:50"))
        assertEquals(LocalTime.parse("16:50"), next(target, "08:00", schedule.copy(ignoredCalendarDates = setOf(target.toString()))))
        assertNull(next(target, "08:00", schedule.copy(noClassDates = setOf(target.toString()))))
    }

    @Test
    fun onlyShowsCoursesForDisplayedWeeksWithoutLimitingTheMakeupSourceWeek() {
        val schedule = calendarSchedule().copy(totalWeeks = 1)
        val now = LocalTime.parse("08:00")
        val regular = LocalDate.parse("2026-09-17")
        val inRangeTarget = LocalDate.parse("2026-09-13")
        assertEquals(emptyList<ScheduleWidgetData.WidgetItem>(), ScheduleWidgetData.classesOn(schedule, regular))
        assertEquals(emptyList<ScheduleWidgetData.WidgetItem>(), ScheduleWidgetData.classesOn(schedule, target, remoteCalendar = calendar))
        assertNull(ScheduleWidgetData.nextRefreshTime(schedule, regular, now))
        assertNull(ScheduleWidgetData.nextRefreshTime(schedule, target, now, calendar))
        val inRangeCalendar = calendar.copy(adjustments = listOf(calendar.adjustments.single().copy(date = inRangeTarget.toString())))
        assertEquals(listOf("上午补课", "下午补课"),
            ScheduleWidgetData.classesOn(schedule, inRangeTarget, remoteCalendar = inRangeCalendar).map { it.courseName })
        assertEquals(LocalTime.parse("10:05"), ScheduleWidgetData.nextRefreshTime(schedule, inRangeTarget, now, inRangeCalendar))
        assertEquals(LocalTime.parse("10:05"), ScheduleWidgetData.nextRefreshTime(schedule.copy(totalWeeks = 2), target, now, calendar))
    }

    @Test
    fun headerShowsDateWeekAndWeekday() {
        assertEquals("9.10 第1周 周四", ScheduleWidgetData.headerInfo(LocalDate.parse("2026-09-10"), 1, 19))
        assertEquals("1.1 假期中 周五", ScheduleWidgetData.headerInfo(LocalDate.parse("2027-01-01"), 0, 19))
        assertEquals("9.10 第19周 周四", ScheduleWidgetData.headerInfo(LocalDate.parse("2026-09-10"), 19, 19))
        assertEquals("9.10 假期中 周四", ScheduleWidgetData.headerInfo(LocalDate.parse("2026-09-10"), 20, 19))
    }

    @Test
    fun parsesCourseColorWithFallback() {
        assertEquals(0xFF4F86C6.toInt(), ScheduleWidgetData.parseColor("#4F86C6", 1))
        assertEquals(1, ScheduleWidgetData.parseColor("red", 1))
        assertEquals(1, ScheduleWidgetData.parseColor("", 1))
    }
}
