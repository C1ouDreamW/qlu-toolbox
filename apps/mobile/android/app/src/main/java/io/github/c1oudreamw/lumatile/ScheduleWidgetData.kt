package io.github.c1oudreamw.lumatile

import android.content.Context
import java.io.DataInputStream
import java.io.File
import java.nio.ByteBuffer
import java.time.LocalDate
import java.time.LocalTime

/**
 * 桌面课表小组件的领域逻辑：周次推算、当天课程筛选和教室名称缩写。
 * 规则与共享包 packages/academic-core 的 TypeScript 实现保持一致；
 * 小组件运行在 RemoteViews 环境中，无法复用 WebView 侧逻辑，因此用 Kotlin 单独实现。
 */
internal object ScheduleWidgetData {
    internal data class WidgetMeeting(
        val weeks: Set<Int>,
        val weekday: Int?,
        val startPeriod: Int?,
        val endPeriod: Int?,
        val location: String,
    )

    internal data class WidgetCourse(
        val name: String,
        val color: String,
        val meetings: List<WidgetMeeting>,
    )

    internal data class ManualDateOverride(val date: String, val sourceDate: String)

    internal data class ParsedSchedule(
        val startDate: LocalDate,
        val totalWeeks: Int,
        val periodStarts: List<String>,
        val periodEnds: List<String>,
        val noClassDates: Set<String>,
        val dateOverrides: List<ManualDateOverride> = emptyList(),
        val courses: List<WidgetCourse>,
        val followRemoteCalendar: Boolean = true,
        val ignoredCalendarDates: Set<String> = emptySet(),
    )

    internal data class RemoteHoliday(
        val startDate: String,
        val endDate: String,
        val name: String,
        val suspendClasses: Boolean,
    )

    internal data class RemoteAdjustment(
        val date: String,
        val label: String,
        val sourceDate: String,
        val sourceWeek: Long,
        val actsAsWeekday: Int,
    )

    internal data class RemoteCalendar(
        val holidays: List<RemoteHoliday> = emptyList(),
        val adjustments: List<RemoteAdjustment> = emptyList(),
    )

    internal data class DaySource(val week: Long, val weekday: Int)

    internal data class WidgetItem(
        val courseName: String,
        val location: String,
        val timeText: String,
        val color: Int,
    )

    internal data class WidgetHeader(
        val scheduleName: String,
        val info: String,
    )

    internal data class ActiveSchedule(
        val name: String,
        val schedule: ParsedSchedule,
    )

    /** 与 academic-core 的 weekForDate 相同：开学日期向前对齐到周一，整 7 天进一周。 */
    internal fun weekForDate(startDate: LocalDate, date: LocalDate): Int {
        val monday = startDate.minusDays(((startDate.dayOfWeek.value + 6) % 7).toLong())
        // floorDiv 对开学前的日期向下取整，与 TypeScript 的 Math.floor 一致
        return Math.floorDiv(date.toEpochDay() - monday.toEpochDay(), 7).toInt() + 1
    }

    /** 与 academic-core 的 resolveScheduleDay 使用同一优先级，null 表示当天停课。 */
    internal fun resolveDaySource(schedule: ParsedSchedule, date: LocalDate, remoteCalendar: RemoteCalendar): DaySource? {
        fun source(day: LocalDate) = DaySource(weekForDate(schedule.startDate, day).toLong(), day.dayOfWeek.value)
        val key = date.toString()
        val overrides = schedule.dateOverrides
        overrides.find { it.date == key }?.let { return source(runCatching { LocalDate.parse(it.sourceDate) }.getOrNull() ?: date) }
        if (key in schedule.noClassDates || overrides.any { it.sourceDate == key }) return null

        val ignored = schedule.ignoredCalendarDates
        if (schedule.followRemoteCalendar && key !in ignored) {
            remoteCalendar.adjustments.find { it.date == key }?.let { return DaySource(it.sourceWeek, it.actsAsWeekday) }
            if (remoteCalendar.holidays.any { it.suspendClasses && key >= it.startDate && key <= it.endDate }) return null
            val moved = remoteCalendar.adjustments.any { adjustment ->
                adjustment.sourceDate == key && adjustment.date !in ignored && adjustment.date !in schedule.noClassDates &&
                    overrides.none { it.date == adjustment.date || it.sourceDate == adjustment.date }
            }
            if (moved) return null
        }
        return source(date)
    }

    private fun meetingsOn(schedule: ParsedSchedule, date: LocalDate, calendar: RemoteCalendar): Sequence<TimedMeeting> {
        if (weekForDate(schedule.startDate, date) !in 1..schedule.totalWeeks) return emptySequence()
        val source = resolveDaySource(schedule, date, calendar) ?: return emptySequence()
        if (source.week !in 1L..Int.MAX_VALUE.toLong()) return emptySequence()
        val week = source.week.toInt()
        return sequence {
            for (course in schedule.courses) {
                for (meeting in course.meetings) {
                    if (meeting.weekday != source.weekday || week !in meeting.weeks) continue
                    val startPeriod = meeting.startPeriod ?: continue
                    val endPeriod = meeting.endPeriod ?: continue
                    val start = schedule.periodStarts.getOrNull(startPeriod - 1) ?: continue
                    val end = schedule.periodEnds.getOrNull(endPeriod - 1) ?: continue
                    yield(TimedMeeting(course, meeting, startPeriod, endPeriod, start, end))
                }
            }
        }
    }

    internal fun classesOn(
        schedule: ParsedSchedule,
        date: LocalDate,
        now: LocalTime? = null,
        remoteCalendar: RemoteCalendar = RemoteCalendar(),
    ): List<WidgetItem> = meetingsOn(schedule, date, remoteCalendar)
        .filter { now == null || parseTimeOrNull(it.end)?.isAfter(now) == true }
        .sortedWith(compareBy({ it.startPeriod }, { it.endPeriod }))
        .map {
            WidgetItem(
                courseName = it.course.name,
                location = abbreviateLocation(it.meeting.location),
                timeText = "${it.start} - ${it.end}",
                color = parseColor(it.course.color, DEFAULT_BAR_COLOR),
            )
        }.toList()

    internal fun nextRefreshTime(
        schedule: ParsedSchedule,
        today: LocalDate,
        now: LocalTime,
        remoteCalendar: RemoteCalendar = RemoteCalendar(),
    ): LocalTime? = meetingsOn(schedule, today, remoteCalendar)
        .mapNotNull { parseTimeOrNull(it.end) }
        .filter { it.isAfter(now) }
        .minOrNull()

    internal fun parseRemoteCalendar(payload: String): RemoteCalendar? {
        return try {
            val json = JsonCodec.parseObject(payload)
            if (json.keys != setOf("holidays", "adjustments")) return null
            val holidays = JsonCodec.asList(json["holidays"])?.map { raw ->
                val row = JsonCodec.asMap(raw) ?: return null
                val hasSuspendClasses = "suspendClasses" in row
                if (row.size != (if (hasSuspendClasses) 4 else 3)) return null
                val startDate = calendarDate(row["startDate"]) ?: return null
                val endDate = calendarDate(row["endDate"]) ?: return null
                val name = calendarLabel(row["name"]) ?: return null
                val suspendClasses = if (hasSuspendClasses) row["suspendClasses"] as? Boolean ?: return null else true
                if (endDate < startDate) return null
                RemoteHoliday(startDate, endDate, name, suspendClasses)
            } ?: return null

            val targetDates = mutableSetOf<String>()
            val adjustments = JsonCodec.asList(json["adjustments"])?.map { raw ->
                val row = JsonCodec.asMap(raw) ?: return null
                if (row.keys != setOf("date", "label", "sourceDate", "sourceWeek", "actsAsWeekday")) return null
                val date = calendarDate(row["date"]) ?: return null
                val label = calendarLabel(row["label"]) ?: return null
                val sourceDate = calendarDate(row["sourceDate"]) ?: return null
                val sourceWeek = calendarInteger(row["sourceWeek"]) ?: return null
                val weekday = calendarInteger(row["actsAsWeekday"]) ?: return null
                if (weekday !in 1L..7L || !targetDates.add(date) || holidays.any { date >= it.startDate && date <= it.endDate }) return null
                RemoteAdjustment(date, label, sourceDate, sourceWeek, weekday.toInt())
            } ?: return null

            RemoteCalendar(holidays, adjustments)
        } catch (_: Exception) {
            null
        }
    }

    private fun calendarDate(value: Any?): String? {
        val date = value as? String ?: return null
        if (!DATE_KEY.matches(date) || date.startsWith("0000")) return null
        return runCatching { LocalDate.parse(date).toString().takeIf { it == date } }.getOrNull()
    }

    private fun calendarLabel(value: Any?): String? {
        val label = value as? String ?: return null
        return label.trim().takeIf { it.isNotEmpty() && label.codePointCount(0, label.length) <= 64 }
    }

    private fun calendarInteger(value: Any?): Long? {
        if (value !is Number) return null
        return JsonCodec.asLongOrNull(value)?.takeIf { it in 1L..MAX_SAFE_JS_INTEGER }
    }

    internal fun loadRemoteCalendar(file: File): RemoteCalendar {
        return try {
            file.inputStream().use { input ->
                val size = input.channel.size()
                if (size > MAX_REMOTE_CALENDAR_BYTES) return RemoteCalendar()
                val bytes = ByteArray(size.toInt())
                DataInputStream(input).readFully(bytes)
                val payload = Charsets.UTF_8.newDecoder().decode(ByteBuffer.wrap(bytes)).toString()
                parseRemoteCalendar(payload) ?: RemoteCalendar()
            }
        } catch (_: Exception) {
            RemoteCalendar()
        }
    }

    internal fun loadRemoteCalendar(context: Context): RemoteCalendar {
        val directory = runCatching { context.filesDir }.getOrNull() ?: return RemoteCalendar()
        return loadRemoteCalendar(File(directory, REMOTE_CALENDAR_FILE))
    }

    /**
     * 教室名称简化：只去掉开头的"长清校区"前缀，其余（楼号、教室号、JT 标识）原样保留。
     * JT 楼与不带 JT 的公教楼是不同楼栋，故不做任何缩写合并。
     */
    internal fun abbreviateLocation(value: String): String {
        return value.trim().removePrefix("长清校区")
    }

    internal fun headerInfo(date: LocalDate, week: Int, totalWeeks: Int): String {
        val weekText = if (week in 1..totalWeeks) "第${week}周" else "假期中"
        return "${date.monthValue}.${date.dayOfMonth} $weekText ${WEEKDAY_NAMES[date.dayOfWeek.value - 1]}"
    }

    internal fun parseColor(value: String, fallback: Int): Int {
        val hex = value.trim()
        if (!Regex("^#[0-9a-fA-F]{6}$").matches(hex)) return fallback
        return (0xFF shl 24) or hex.substring(1).toInt(16)
    }

    internal fun loadHeader(context: Context, today: LocalDate): WidgetHeader? {
        val active = loadActive(context) ?: return null
        val week = weekForDate(active.schedule.startDate, today)
        return WidgetHeader(active.name, headerInfo(today, week, active.schedule.totalWeeks))
    }

    internal fun loadDay(context: Context, date: LocalDate, now: LocalTime? = null): List<WidgetItem> {
        val active = loadActive(context) ?: return emptyList()
        return classesOn(active.schedule, date, now, loadRemoteCalendar(context))
    }

    /**
     * 计算今天剩余课程中最近的结束时间点（epoch 毫秒），用于设置精确刷新闹钟，
     * 使"上完一节课后该课自动隐藏"无需等待 30 分钟兜底周期。
     */
    internal fun nextTodayRefreshEpoch(
        context: Context,
        now: LocalTime,
        today: LocalDate = LocalDate.now(),
    ): Long? {
        val active = loadActive(context) ?: return null
        return nextRefreshTime(active.schedule, today, now, loadRemoteCalendar(context))?.let {
            today.atTime(it).atZone(java.time.ZoneId.systemDefault()).toInstant().toEpochMilli()
        }
    }

    /** 与课表页一致（SchedulePage.vue）：优先 isActive 的课表，否则取最近更新的一张。 */
    private fun loadActive(context: Context): ActiveSchedule? {
        val list = runCatching { ScheduleDatabase.get(context).schedules().list() }.getOrNull() ?: return null
        val entity = list.firstOrNull { it.isActive } ?: list.firstOrNull() ?: return null
        val codec = runCatching { ScheduleStorageCodec(LocalCrypto.default(context)) }.getOrNull() ?: return null
        val parsed = decodeAndParseSchedule(entity.payload) { stored -> codec.decode(stored).plaintext } ?: return null
        return ActiveSchedule(entity.name, parsed)
    }

    /**
     * 解密并解析课表负载，供桌面小组件与纯 JVM 单测共用。
     * Direct Boot 未解锁、Keystore 不可用或密文损坏时返回 null，不阻断小组件生命周期。
     */
    internal fun decodeAndParseSchedule(
        storedPayload: String,
        decoder: (String) -> String,
    ): ParsedSchedule? = try {
        parseSchedule(decoder(storedPayload))
    } catch (_: Exception) {
        null
    }

    internal fun parseSchedule(payload: String): ParsedSchedule? = try {
        val json = JsonCodec.parseObject(payload)
        if (JsonCodec.asIntOrNull(json["schemaVersion"]) != 1) null
        else {
            val periods = JsonCodec.asList(json["periods"]) ?: return null
            val noClassDates = mutableSetOf<String>()
            val noClassJson = JsonCodec.asList(json["noClassDates"]) ?: emptyList()
            for (item in noClassJson) {
                val date = JsonCodec.asMap(item)?.get("date")?.let(JsonCodec::asTrimmedString).orEmpty()
                if (date.isNotEmpty()) noClassDates.add(date)
            }
            val dateOverrides = mutableListOf<ManualDateOverride>()
            val overridesJson = JsonCodec.asList(json["dateOverrides"]) ?: emptyList()
            for (item in overridesJson) {
                val map = JsonCodec.asMap(item) ?: continue
                val date = JsonCodec.asTrimmedString(map["date"])
                val sourceDate = JsonCodec.asTrimmedString(map["sourceDate"])
                if (date.isNotBlank() && sourceDate.isNotBlank()) dateOverrides.add(ManualDateOverride(date, sourceDate))
            }
            val courses = mutableListOf<WidgetCourse>()
            val coursesJson = JsonCodec.asList(json["courses"]) ?: return null
            for (rawCourse in coursesJson) {
                val course = JsonCodec.asMap(rawCourse) ?: continue
                val meetings = mutableListOf<WidgetMeeting>()
                val meetingsJson = JsonCodec.asList(course["meetings"]) ?: emptyList()
                for (rawMeeting in meetingsJson) {
                    val meeting = JsonCodec.asMap(rawMeeting) ?: continue
                    val weeksJson = JsonCodec.asList(meeting["weeks"]) ?: emptyList()
                    meetings.add(WidgetMeeting(
                        weeks = weeksJson.mapNotNull(JsonCodec::asIntOrNull).toSet(),
                        weekday = JsonCodec.asIntOrNull(meeting["weekday"]),
                        startPeriod = JsonCodec.asIntOrNull(meeting["startPeriod"]),
                        endPeriod = JsonCodec.asIntOrNull(meeting["endPeriod"]),
                        location = JsonCodec.asTrimmedString(meeting["location"]),
                    ))
                }
                courses.add(WidgetCourse(
                    name = JsonCodec.asTrimmedString(course["name"]),
                    color = JsonCodec.asTrimmedString(course["color"]),
                    meetings = meetings,
                ))
            }
            ParsedSchedule(
                startDate = LocalDate.parse(JsonCodec.asTrimmedString(json["startDate"])),
                totalWeeks = JsonCodec.asIntOrNull(json["totalWeeks"]) ?: 0,
                periodStarts = periods.map { JsonCodec.asTrimmedString(JsonCodec.asMap(it)?.get("start")) },
                periodEnds = periods.map { JsonCodec.asTrimmedString(JsonCodec.asMap(it)?.get("end")) },
                noClassDates = noClassDates,
                dateOverrides = dateOverrides,
                courses = courses,
                followRemoteCalendar = json["followRemoteCalendar"] as? Boolean ?: true,
                ignoredCalendarDates = JsonCodec.asList(json["ignoredCalendarDates"]).orEmpty().mapNotNull(::calendarDate).toSet(),
            )
        }
    } catch (_: Exception) { null }

    private fun parseTimeOrNull(value: String): LocalTime? = try { LocalTime.parse(value) } catch (_: Exception) { null }

    private data class TimedMeeting(
        val course: WidgetCourse,
        val meeting: WidgetMeeting,
        val startPeriod: Int,
        val endPeriod: Int,
        val start: String,
        val end: String,
    )

    internal const val REMOTE_CALENDAR_FILE = "remote-academic-calendar.json"
    internal const val MAX_REMOTE_CALENDAR_BYTES = 256 * 1024
    private const val MAX_SAFE_JS_INTEGER = 9_007_199_254_740_991L
    private val DATE_KEY = Regex("\\d{4}-\\d{2}-\\d{2}")
    private val WEEKDAY_NAMES = listOf("周一", "周二", "周三", "周四", "周五", "周六", "周日")

    private val DEFAULT_BAR_COLOR: Int = 0xFF4F86C6.toInt()
}
