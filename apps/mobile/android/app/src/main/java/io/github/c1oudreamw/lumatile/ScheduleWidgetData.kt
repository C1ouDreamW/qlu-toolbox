package io.github.c1oudreamw.lumatile

import android.content.Context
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

    internal data class ParsedSchedule(
        val startDate: LocalDate,
        val totalWeeks: Int,
        val periodStarts: List<String>,
        val periodEnds: List<String>,
        val noClassDates: Set<String>,
        val dateOverrides: Map<String, String> = emptyMap(),
        val courses: List<WidgetCourse>,
    )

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

    internal fun classesOn(schedule: ParsedSchedule, date: LocalDate, now: LocalTime? = null): List<WidgetItem> {
        val sourceDate = schedule.dateOverrides[date.toString()]?.let { runCatching { LocalDate.parse(it) }.getOrNull() } ?: date
        val isOverrideSource = schedule.dateOverrides.values.any { it == date.toString() }
        if ((schedule.noClassDates.contains(date.toString()) || isOverrideSource)
            && !schedule.dateOverrides.containsKey(date.toString())) return emptyList()
        val week = weekForDate(schedule.startDate, sourceDate)
        val sourceWeekday = sourceDate.dayOfWeek.value
        val matched = mutableListOf<Match>()
        for (course in schedule.courses) {
            val color = parseColor(course.color, DEFAULT_BAR_COLOR)
            for (meeting in course.meetings) {
                val weekday = meeting.weekday ?: continue
                val startPeriod = meeting.startPeriod ?: continue
                val endPeriod = meeting.endPeriod ?: continue
                if (weekday != sourceWeekday || week !in meeting.weeks) continue
                val start = schedule.periodStarts.getOrNull(startPeriod - 1) ?: continue
                val end = schedule.periodEnds.getOrNull(endPeriod - 1) ?: continue
                // 过滤已上完的课：传入 now 时，结束时间不晚于 now 的课不再显示
                if (now != null) {
                    val endTime = parseTimeOrNull(end) ?: continue
                    if (!endTime.isAfter(now)) continue
                }
                matched.add(Match(startPeriod, endPeriod, WidgetItem(
                    courseName = course.name,
                    location = abbreviateLocation(meeting.location),
                    timeText = "$start - $end",
                    color = color,
                )))
            }
        }
        return matched.sortedWith(compareBy({ it.startPeriod }, { it.endPeriod })).map { it.item }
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
        return classesOn(active.schedule, date, now)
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
        val schedule = active.schedule
        val sourceDate = schedule.dateOverrides[today.toString()]?.let { runCatching { LocalDate.parse(it) }.getOrNull() } ?: today
        val isOverrideSource = schedule.dateOverrides.values.any { it == today.toString() }
        if ((schedule.noClassDates.contains(today.toString()) || isOverrideSource)
            && !schedule.dateOverrides.containsKey(today.toString())) return null
        val week = weekForDate(schedule.startDate, sourceDate)
        var next: LocalTime? = null
        for (course in schedule.courses) {
            for (meeting in course.meetings) {
                val weekday = meeting.weekday ?: continue
                val endPeriod = meeting.endPeriod ?: continue
                if (weekday != sourceDate.dayOfWeek.value || week !in meeting.weeks) continue
                val end = schedule.periodEnds.getOrNull(endPeriod - 1) ?: continue
                val endTime = parseTimeOrNull(end) ?: continue
                if (endTime.isAfter(now) && (next == null || endTime.isBefore(next))) next = endTime
            }
        }
        return next?.let {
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
            val dateOverrides = mutableMapOf<String, String>()
            val overridesJson = JsonCodec.asList(json["dateOverrides"]) ?: emptyList()
            for (item in overridesJson) {
                val map = JsonCodec.asMap(item) ?: continue
                val date = JsonCodec.asTrimmedString(map["date"])
                val sourceDate = JsonCodec.asTrimmedString(map["sourceDate"])
                if (date.isNotBlank() && sourceDate.isNotBlank()) dateOverrides[date] = sourceDate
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
            )
        }
    } catch (_: Exception) { null }

    private fun parseTimeOrNull(value: String): LocalTime? = try { LocalTime.parse(value) } catch (_: Exception) { null }

    private data class Match(val startPeriod: Int, val endPeriod: Int, val item: WidgetItem)

    private val WEEKDAY_NAMES = listOf("周一", "周二", "周三", "周四", "周五", "周六", "周日")

    private val DEFAULT_BAR_COLOR: Int = 0xFF4F86C6.toInt()
}
