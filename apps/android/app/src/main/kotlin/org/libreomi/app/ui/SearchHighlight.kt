package org.libreomi.app.ui

import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import java.net.URLDecoder
import java.net.URLEncoder
import uniffi.weft.Conversation
import uniffi.weft.ConversationSummary
import uniffi.weft.SearchMatchRange
import uniffi.weft.SearchSnippet
import uniffi.weft.conversationSearchSnippet
import uniffi.weft.searchCount
import uniffi.weft.searchMatchRanges

/** 목록 카드 검색 스니펫 최대 글자 수. */
internal const val SEARCH_SNIPPET_MAX_CHARS = 120u

/** UTF-16 코드 유닛 기준 클램프·병합된 하이라이트 범위(끝 미포함). */
data class ClampedMatchRange(
    val start: Int,
    val end: Int,
)

/** 대화 내 검색 대상 필드 종류. */
enum class SearchFieldKind {
    TITLE,
    SUMMARY,
    SEGMENT,
    MARKER,
}

/** `ConversationScreen`의 `LazyColumn` 항목과 1:1로 대응하는 검색 대상 텍스트. */
data class ConversationSearchItem(
    val key: String,
    val listItemIndex: Int,
    val fieldKind: SearchFieldKind,
    val text: String,
)

/** 문서 순서대로 펼친 단일 매칭 위치. */
data class ConversationSearchHit(
    val itemKey: String,
    val listItemIndex: Int,
    val matchIndexInField: Int,
    val fieldKind: SearchFieldKind,
)

/** 대화 전체의 검색 매칭 결과(필드별 UTF-16 범위 + 순환 점프 목록). */
data class ConversationSearchIndex(
    val query: String,
    val fieldsByKey: Map<String, List<ClampedMatchRange>>,
    val hits: List<ConversationSearchHit>,
    val totalCount: Int,
) {
    companion object {
        val EMPTY = ConversationSearchIndex(
            query = "",
            fieldsByKey = emptyMap(),
            hits = emptyList(),
            totalCount = 0,
        )
    }
}

/** Navigation 라우트 인자를 JVM 테스트 안전 UTF-8 퍼센트 인코딩으로 감싼다(공백은 `%20`, `+`는 `%2B`). */
internal fun encodeRouteQueryArg(value: String): String =
    URLEncoder.encode(value, Charsets.UTF_8.name()).replace("+", "%20")

/** 퍼센트 인코딩된 라우트 인자를 복원한다. 잘못된 시퀀스는 원문을 그대로 돌려준다. */
internal fun decodeRouteQueryArg(value: String): String =
    try {
        URLDecoder.decode(value.replace("+", "%2B"), Charsets.UTF_8.name())
    } catch (_: IllegalArgumentException) {
        value
    }

/**
 * 코어 FFI `SearchMatchRange`(UTF-16 오프셋)를 Kotlin `String.length` 범위로 클램프하고
 * 빈/역전 구간을 제거한 뒤 겹치거나 맞닿은 구간을 정렬·병합한다.
 */
fun clampUtf16Ranges(
    textLength: Int,
    ranges: List<SearchMatchRange>,
): List<ClampedMatchRange> {
    if (textLength <= 0 || ranges.isEmpty()) return emptyList()
    val max = textLength.toLong()
    val sorted = ranges.mapNotNull { range ->
        val start = range.startUtf16.toLong().coerceIn(0L, max).toInt()
        val end = range.endUtf16.toLong().coerceIn(0L, max).toInt()
        if (start < end) ClampedMatchRange(start, end) else null
    }.sortedWith(compareBy<ClampedMatchRange> { it.start }.thenBy { it.end })
    if (sorted.isEmpty()) return emptyList()
    val merged = ArrayList<ClampedMatchRange>(sorted.size)
    for (range in sorted) {
        val last = merged.lastOrNull()
        if (last != null && range.start <= last.end) {
            merged[merged.lastIndex] = last.copy(end = maxOf(last.end, range.end))
        } else {
            merged.add(range)
        }
    }
    return merged
}

/** 클램프된 UTF-16 매칭 범위에 `SpanStyle` 강조를 입힌 `AnnotatedString`을 만든다. */
fun buildHighlightedText(
    text: String,
    ranges: List<ClampedMatchRange>,
    highlightStyle: SpanStyle,
    activeMatchIndex: Int? = null,
    activeHighlightStyle: SpanStyle? = null,
): AnnotatedString = buildAnnotatedString {
    append(text)
    ranges.forEachIndexed { idx, range ->
        val safeStart = range.start.coerceIn(0, text.length)
        val safeEnd = range.end.coerceIn(0, text.length)
        if (safeStart < safeEnd) {
            val style = if (activeMatchIndex == idx && activeHighlightStyle != null) {
                activeHighlightStyle
            } else {
                highlightStyle
            }
            addStyle(style, safeStart, safeEnd)
        }
    }
}

/** 코어 `SearchMatchRange` 목록을 받아 강조된 `AnnotatedString`을 만든다. */
fun buildHighlightedTextFromFfi(
    text: String,
    ranges: List<SearchMatchRange>,
    highlightStyle: SpanStyle,
    activeMatchIndex: Int? = null,
    activeHighlightStyle: SpanStyle? = null,
): AnnotatedString = buildHighlightedText(
    text = text,
    ranges = clampUtf16Ranges(text.length, ranges),
    highlightStyle = highlightStyle,
    activeMatchIndex = activeMatchIndex,
    activeHighlightStyle = activeHighlightStyle,
)

/**
 * `ConversationScreen`의 `LazyColumn` 배치와 동일한 인덱스 계산으로 검색 대상 목록을 만든다.
 * 제목 → 요약 → 타임라인(마커·전사 조각, 화면 표시 문자열 그대로) 순서를 유지한다.
 */
fun buildConversationSearchItems(
    conversation: Conversation,
    jobsCount: Int,
    hasSuggestions: Boolean,
    timeline: List<ConversationTimelineItem>,
    showRawIndices: Set<Int>,
    markerText: (marker: uniffi.weft.Marker) -> String,
): List<ConversationSearchItem> {
    val items = ArrayList<ConversationSearchItem>(timeline.size + 2)
    var index = 0
    // 0: header
    if (conversation.title.isNotEmpty()) {
        items.add(ConversationSearchItem("header", index, SearchFieldKind.TITLE, conversation.title))
    }
    index += 1 // header
    index += 1 // audio_bar
    index += jobsCount.coerceAtLeast(0)
    if (conversation.fragment) index += 1
    index += 1 // summary heading
    // summary body
    if (conversation.summary.isNotEmpty()) {
        items.add(ConversationSearchItem("summary", index, SearchFieldKind.SUMMARY, conversation.summary))
    }
    index += 1 // summary body
    if (hasSuggestions) index += 1
    index += 1 // transcript heading
    for (entry in timeline) {
        when (entry) {
            is ConversationTimelineItem.MarkerItem -> {
                items.add(
                    ConversationSearchItem(
                        key = "mrk_${entry.marker.id}",
                        listItemIndex = index,
                        fieldKind = SearchFieldKind.MARKER,
                        text = markerText(entry.marker),
                    ),
                )
            }
            is ConversationTimelineItem.SegmentItem -> {
                val rawText = entry.segment.rawText
                val displayText = if (rawText != null && entry.index in showRawIndices) rawText else entry.segment.text
                items.add(
                    ConversationSearchItem(
                        key = "seg_${entry.index}",
                        listItemIndex = index,
                        fieldKind = SearchFieldKind.SEGMENT,
                        text = displayText,
                    ),
                )
            }
        }
        index += 1
    }
    return items
}

/**
 * 코어 FFI `searchMatchRanges`·`searchCount`를 재사용해 대화 내 매칭 인덱스를 만든다.
 * 화면 스레드 밖(`Dispatchers.Default` 등)에서 호출한다.
 */
fun indexConversationMatches(
    query: String,
    items: List<ConversationSearchItem>,
): ConversationSearchIndex {
    val trimmed = query.trim()
    if (trimmed.isEmpty() || items.isEmpty()) {
        return ConversationSearchIndex.EMPTY.copy(query = trimmed)
    }
    val fieldsByKey = linkedMapOf<String, List<ClampedMatchRange>>()
    val hits = ArrayList<ConversationSearchHit>()
    val texts = ArrayList<String>(items.size)
    for (item in items) {
        texts.add(item.text)
        val clamped = clampUtf16Ranges(item.text.length, searchMatchRanges(item.text, trimmed))
        if (clamped.isNotEmpty()) {
            fieldsByKey[item.key] = clamped
            clamped.indices.forEach { matchIdx ->
                hits.add(
                    ConversationSearchHit(
                        itemKey = item.key,
                        listItemIndex = item.listItemIndex,
                        matchIndexInField = matchIdx,
                        fieldKind = item.fieldKind,
                    ),
                )
            }
        }
    }
    val coreTotal = searchCount(texts, trimmed).toInt()
    val total = minOf(coreTotal, hits.size)
    return ConversationSearchIndex(
        query = trimmed,
        fieldsByKey = fieldsByKey,
        hits = hits.take(total),
        totalCount = total,
    )
}

/** 이전(`step = -1`) / 다음(`step = +1`) 매칭 인덱스를 순환 계산한다. */
fun nextSearchHitIndex(current: Int, total: Int, step: Int): Int {
    if (total <= 0) return -1
    if (current !in 0 until total) return if (step >= 0) 0 else total - 1
    return ((current + step) % total + total) % total
}

/**
 * 목록 검색 카드용 스니펫을 코어 FFI `conversationSearchSnippet`으로 만든다.
 * 요약 → preview → (필요 시에만) 본문 전사 조각 순으로 매칭된 문맥을 뽑는다.
 */
fun buildConversationListSearchSnippet(
    summary: ConversationSummary,
    query: String,
    maxChars: UInt = SEARCH_SNIPPET_MAX_CHARS,
    loadConversation: () -> Conversation?,
): SearchSnippet? {
    val trimmed = query.trim()
    if (trimmed.isEmpty()) return null
    if (summary.summary.isNotBlank() && searchMatchRanges(summary.summary, trimmed).isNotEmpty()) {
        return conversationSearchSnippet(summary.summary, trimmed, maxChars)
    }
    if (summary.preview.isNotBlank() && searchMatchRanges(summary.preview, trimmed).isNotEmpty()) {
        return conversationSearchSnippet(summary.preview, trimmed, maxChars)
    }
    val full = loadConversation()
    val matchedSegment = full?.segments?.firstOrNull { seg ->
        seg.text.isNotBlank() && searchMatchRanges(seg.text, trimmed).isNotEmpty()
    }
    if (matchedSegment != null) {
        return conversationSearchSnippet(matchedSegment.text, trimmed, maxChars)
    }
    return null
}
