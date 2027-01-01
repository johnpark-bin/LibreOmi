package org.libreomi.app.ui

import androidx.compose.ui.unit.DpRect
import androidx.compose.ui.unit.dp
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.weft.Backend
import uniffi.weft.Conversation
import uniffi.weft.ConversationSummary

class AdaptiveLayoutTest {
    @Test
    fun widthAndHeightClassesMatchMaterialBoundaries() {
        assertEquals(WidthClass.COMPACT, computeWidthClass(0f))
        assertEquals(WidthClass.COMPACT, computeWidthClass(599.9f))
        assertEquals(WidthClass.MEDIUM, computeWidthClass(600f))
        assertEquals(WidthClass.MEDIUM, computeWidthClass(839.9f))
        assertEquals(WidthClass.EXPANDED, computeWidthClass(840f))
        assertEquals(WidthClass.EXPANDED, computeWidthClass(1280f))

        assertEquals(HeightClass.COMPACT, computeHeightClass(360f))
        assertEquals(HeightClass.COMPACT, computeHeightClass(479.9f))
        assertEquals(HeightClass.MEDIUM, computeHeightClass(480f))
        assertEquals(HeightClass.MEDIUM, computeHeightClass(899.9f))
        assertEquals(HeightClass.EXPANDED, computeHeightClass(900f))
    }

    /**
     * WF-04 개정(`docs/11-ui-guide.md` §6 단일 시선 캔버스):
     * - 대기 중(`isListening = false`)에는 전 폼팩터에서 중앙 집중 단일 캔버스(`useLiveTwoColumn(false) == false`)를 쓴다.
     * - 녹음 중(`isListening = true`)에도 `Compact`·`Medium` 세로(Galaxy Fold 펼침 정사각형 ~700dp 포함)는
     *   상단 컴팩트 제어 바 + 전체 폭 전사문을 쓰므로 `false`다.
     * - 녹음 중이면서 `Expanded`(≥840dp 대형 태블릿) 또는 `HeightClass.COMPACT`(눕힌 가로, ≥560dp)일 때만 2열을 쓴다.
     * 기존 `useLiveTwoColumn` 프로퍼티 검증을 삭제·약화하지 않고 대기/녹음 2상태 × 전 폼팩터 단언으로 강화했다.
     */
    @Test
    fun adaptiveInfoDetectsOrientationTwoPaneAndLiveTwoColumn() {
        val phonePortrait = WindowAdaptiveInfo(412f, 915f)
        assertFalse(phonePortrait.isLandscape)
        assertFalse(phonePortrait.useTwoPane)
        assertFalse(phonePortrait.useLiveTwoColumn(isListening = false))
        assertFalse(phonePortrait.useLiveTwoColumn(isListening = true))

        val smallLandscape = WindowAdaptiveInfo(559f, 360f)
        assertTrue(smallLandscape.isLandscape)
        assertFalse(smallLandscape.useTwoPane)
        assertFalse(smallLandscape.useLiveTwoColumn(isListening = false))
        assertFalse(smallLandscape.useLiveTwoColumn(isListening = true))

        val widePhoneLandscape = WindowAdaptiveInfo(580f, 360f)
        assertTrue(widePhoneLandscape.isLandscape)
        assertEquals(WidthClass.COMPACT, widePhoneLandscape.widthClass)
        assertEquals(HeightClass.COMPACT, widePhoneLandscape.heightClass)
        assertFalse(widePhoneLandscape.useTwoPane)
        assertFalse(widePhoneLandscape.useLiveTwoColumn(isListening = false))
        assertTrue(widePhoneLandscape.useLiveTwoColumn(isListening = true))

        val foldSquare = WindowAdaptiveInfo(700f, 720f)
        assertEquals(WidthClass.MEDIUM, foldSquare.widthClass)
        assertEquals(HeightClass.MEDIUM, foldSquare.heightClass)
        assertTrue(foldSquare.useTwoPane)
        assertFalse(foldSquare.useLiveTwoColumn(isListening = false))
        assertFalse(foldSquare.useLiveTwoColumn(isListening = true))

        val foldUnfolded = WindowAdaptiveInfo(760f, 820f)
        assertEquals(WidthClass.MEDIUM, foldUnfolded.widthClass)
        assertEquals(HeightClass.MEDIUM, foldUnfolded.heightClass)
        assertTrue(foldUnfolded.useTwoPane)
        assertFalse(foldUnfolded.useLiveTwoColumn(isListening = false))
        assertFalse(foldUnfolded.useLiveTwoColumn(isListening = true))

        val foldCompactHeight = WindowAdaptiveInfo(760f, 440f)
        assertEquals(WidthClass.MEDIUM, foldCompactHeight.widthClass)
        assertEquals(HeightClass.COMPACT, foldCompactHeight.heightClass)
        assertFalse(foldCompactHeight.useLiveTwoColumn(isListening = false))
        assertTrue(foldCompactHeight.useLiveTwoColumn(isListening = true))

        val tabletPortrait = WindowAdaptiveInfo(840f, 1180f)
        assertEquals(WidthClass.EXPANDED, tabletPortrait.widthClass)
        assertFalse(tabletPortrait.isLandscape)
        assertTrue(tabletPortrait.useTwoPane)
        assertFalse(tabletPortrait.useLiveTwoColumn(isListening = false))
        assertTrue(tabletPortrait.useLiveTwoColumn(isListening = true))

        val tabletLandscape = WindowAdaptiveInfo(1280f, 800f)
        assertEquals(WidthClass.EXPANDED, tabletLandscape.widthClass)
        assertTrue(tabletLandscape.isLandscape)
        assertTrue(tabletLandscape.useTwoPane)
        assertFalse(tabletLandscape.useLiveTwoColumn(isListening = false))
        assertTrue(tabletLandscape.useLiveTwoColumn(isListening = true))
    }

    @Test
    fun windowSizeAndHingeSanitizationResyncFoldTransitions() {
        // 접힘 직후 LocalWindowInfo가 펼쳐진 값(760dp)을 잠시 유지해도 최신 WindowMetrics(384dp)를 우선한다.
        assertEquals(
            384f to 832f,
            resolveWindowSizeDp(
                metricsWidthDp = 384f,
                metricsHeightDp = 832f,
                containerWidthDp = 760f,
                containerHeightDp = 820f,
                configWidthDp = 384,
                configHeightDp = 800,
            ),
        )
        // WindowMetrics가 없으면 containerDpSize → LocalConfiguration 순으로 폴백한다.
        assertEquals(
            760f to 820f,
            resolveWindowSizeDp(null, null, 760f, 820f, 384, 800),
        )
        assertEquals(
            412f to 915f,
            resolveWindowSizeDp(0f, 0f, 0f, 0f, 412, 915),
        )

        val unfoldedHinge = HingeInfo(
            leftDp = 350f,
            topDp = 0f,
            rightDp = 362f,
            bottomDp = 820f,
            isVertical = true,
            isSeparating = true,
            isHalfOpened = true,
        )
        assertEquals(unfoldedHinge, sanitizeHingeForWindow(unfoldedHinge, 712f, 820f))
        // 접힘→커버 화면 복귀 시 경계 밖·가장자리에 붙은 힌지는 즉시 버린다.
        assertNull(sanitizeHingeForWindow(unfoldedHinge, 340f, 832f))
        assertNull(sanitizeHingeForWindow(unfoldedHinge, 362f, 832f))
        assertNull(sanitizeHingeForWindow(null, 712f, 820f))

        // 접힘→펼침·펼침→접힘 연속 상태 전이 시나리오:
        // 1) 접힘(Compact) → 펼침(Medium): History/Settings 단일 상세에서 2패인으로 복귀하고 Live는 계속 단일 캔버스.
        val folded = WindowAdaptiveInfo(384f, 832f)
        val unfolded = WindowAdaptiveInfo(700f, 720f, HingeInfo(345f, 0f, 355f, 720f, true, true, false))
        assertFalse(folded.useTwoPane)
        assertTrue(unfolded.useTwoPane)
        assertFalse(unfolded.useLiveTwoColumn(isListening = true))
        assertEquals(
            HistoryFoldAction.ReturnToTwoPane,
            resolveHistoryFoldAction(folded.useTwoPane, unfolded.useTwoPane, Routes.CONVERSATION, "c1"),
        )
        assertEquals(
            SettingsFoldAction.ReturnToTwoPane,
            resolveSettingsFoldAction(folded.useTwoPane, unfolded.useTwoPane, Routes.CLOUD_MODELS, Routes.PROCESSING, true),
        )
        // 2) 펼침(Medium) → 접힘(Compact): 선택 대화·설정 상세로 이어지며 힌지 없는 1패인으로 즉시 복귀한다.
        assertEquals(
            HistoryFoldAction.OpenDetail("c1"),
            resolveHistoryFoldAction(unfolded.useTwoPane, folded.useTwoPane, Routes.HISTORY, "c1"),
        )
        assertEquals(
            SettingsFoldAction.OpenDetail(Routes.CLOUD_MODELS),
            resolveSettingsFoldAction(unfolded.useTwoPane, folded.useTwoPane, Routes.SETTINGS, Routes.CLOUD_MODELS, true),
        )
    }

    @Test
    fun adaptiveTwoPaneResetsCachedStartOffsetOnWidthOrHingeChange() {
        val unfoldedHinge = DpRect(345.dp, 0.dp, 355.dp, 720.dp)
        val shiftedHinge = DpRect(420.dp, 0.dp, 430.dp, 820.dp)
        val unfoldedKey = PaneOriginCacheKey(widthDp = 700f, hingeBoundsDp = unfoldedHinge)
        val foldedKey = PaneOriginCacheKey(widthDp = 384f, hingeBoundsDp = null)
        val rotatedKey = PaneOriginCacheKey(widthDp = 700f, hingeBoundsDp = shiftedHinge)

        // 같은 폭·같은 힌지면 기존 캐시(레일 폭 80dp)를 유지한다.
        assertEquals(80f, resolvePaneStartInWindowDp(unfoldedKey, unfoldedKey, cachedStartDp = 80f), 0.01f)
        // 펼침→접힘(폭 변경 + 힌지 해제) 시 즉시 0dp로 초기화된다.
        assertEquals(0f, resolvePaneStartInWindowDp(unfoldedKey, foldedKey, cachedStartDp = 80f), 0.01f)
        // 접힘→펼침(폭 변경 + 힌지 생성) 시 이전 캐시를 버리고 새 측정값이 오기 전까지 0dp를 쓴다.
        assertEquals(0f, resolvePaneStartInWindowDp(foldedKey, unfoldedKey, cachedStartDp = 24f), 0.01f)
        // 폭이 같더라도 힌지 경계가 바뀌면 즉시 0dp로 초기화된다.
        assertEquals(0f, resolvePaneStartInWindowDp(unfoldedKey, rotatedKey, cachedStartDp = 80f), 0.01f)
        // 새 레이아웃 측정값이 들어오면 그 값으로 갱신한다.
        assertEquals(220f, resolvePaneStartInWindowDp(foldedKey, rotatedKey, cachedStartDp = 80f, measuredStartDp = 220f), 0.01f)
    }

    @Test
    fun liveRailWidthClampsCleanlyAcrossTabletAndCompactLandscape() {
        assertEquals(320f, computeLiveRailWidthDp(1028f), 0.01f)
        assertEquals(300f, computeLiveRailWidthDp(688f), 0.01f)
        assertEquals(247f, computeLiveRailWidthDp(588f), 0.5f)
        assertEquals(200f, computeLiveRailWidthDp(468f), 0.5f)
    }

    @Test
    fun hingePosturesAndTwoPaneSplitRespectBookTabletopRailOffsetAndRtl() {
        val bookHinge = parseHingeInfo(
            leftPx = 1080,
            topPx = 0,
            rightPx = 1110,
            bottomPx = 2160,
            density = 3f,
            isVertical = true,
            isSeparating = true,
            isHalfOpened = true,
        )
        assertEquals(360f, bookHinge.leftDp, 0.01f)
        assertEquals(370f, bookHinge.rightDp, 0.01f)
        assertEquals(10f, bookHinge.widthDp, 0.01f)
        val bookInfo = WindowAdaptiveInfo(760f, 720f, bookHinge)
        assertTrue(bookInfo.hingeIsVertical)
        assertTrue(bookInfo.isBookPosture)
        assertFalse(bookInfo.isTabletopPosture)

        // 레일(80dp)만큼 오른쪽에서 시작하는 2패인 컨테이너는 창 좌표의 힌지에서 레일 폭을 뺀 위치로 나눈다.
        val splitWithRail = computeTwoPaneSplit(bookInfo, availableWidthDp = 680f, paneStartInWindowDp = 80f, isRtl = false)
        assertEquals(280f, splitWithRail.leftWidthDp!!, 0.01f)
        assertEquals(10f, splitWithRail.hingeGapDp, 0.01f)

        // RTL에서는 물리적 오른쪽 영역이 시작(list) 패인이 된다.
        val splitRtl = computeTwoPaneSplit(bookInfo, availableWidthDp = 680f, paneStartInWindowDp = 80f, isRtl = true)
        assertEquals(390f, splitRtl.leftWidthDp!!, 0.01f)
        assertEquals(10f, splitRtl.hingeGapDp, 0.01f)

        // 한쪽 패인이 최소 폭(240dp)보다 좁아지면 가중치 분할로 폴백한다.
        val narrowFallback = computeTwoPaneSplit(bookInfo, availableWidthDp = 680f, paneStartInWindowDp = 150f)
        assertNull(narrowFallback.leftWidthDp)
        assertEquals(0f, narrowFallback.hingeGapDp, 0.01f)

        val tabletopHinge = parseHingeInfo(
            leftPx = 0,
            topPx = 900,
            rightPx = 1800,
            bottomPx = 924,
            density = 2f,
            isVertical = false,
            isSeparating = true,
            isHalfOpened = true,
        )
        val tabletopInfo = WindowAdaptiveInfo(900f, 920f, tabletopHinge)
        assertFalse(tabletopInfo.hingeIsVertical)
        assertFalse(tabletopInfo.isBookPosture)
        assertTrue(tabletopInfo.isTabletopPosture)
        assertNull(computeTwoPaneSplit(tabletopInfo, availableWidthDp = 800f).leftWidthDp)
    }

    @Test
    fun foldTransitionsPreserveHistoryAndSettingsSelection() {
        assertEquals(
            HistoryFoldAction.OpenDetail("c1"),
            resolveHistoryFoldAction(wasTwoPane = true, isTwoPane = false, route = Routes.HISTORY, selectedId = "c1"),
        )
        assertEquals(
            HistoryFoldAction.None,
            resolveHistoryFoldAction(wasTwoPane = true, isTwoPane = false, route = Routes.HISTORY, selectedId = null),
        )
        assertEquals(
            HistoryFoldAction.ReturnToTwoPane,
            resolveHistoryFoldAction(wasTwoPane = false, isTwoPane = true, route = Routes.CONVERSATION, selectedId = "c1"),
        )
        assertEquals(
            HistoryFoldAction.None,
            resolveHistoryFoldAction(wasTwoPane = true, isTwoPane = true, route = Routes.CONVERSATION, selectedId = "c1"),
        )

        assertTrue(isSettingsDetailRoute(Routes.PROCESSING))
        assertTrue(isSettingsDetailRoute(Routes.models(ModelFilter.LLM)))
        assertTrue(isSettingsDetailRoutePattern(Routes.MODELS_FILTERED))
        assertFalse(isSettingsDetailRoute(Routes.HISTORY))
        assertEquals("models/llm", resolveSettingsRoute(Routes.MODELS_FILTERED, "llm"))
        assertEquals(Routes.MODELS, settingsBaseRoute(Routes.models(ModelFilter.STT)))
        assertEquals(Routes.DEVICE, settingsBaseRoute(Routes.SD_CARD))

        assertEquals(
            SettingsFoldAction.OpenDetail(Routes.CLOUD_MODELS),
            resolveSettingsFoldAction(
                wasTwoPane = true,
                isTwoPane = false,
                route = Routes.SETTINGS,
                detailRoute = Routes.CLOUD_MODELS,
                detailChosen = true,
            ),
        )
        assertEquals(
            SettingsFoldAction.None,
            resolveSettingsFoldAction(
                wasTwoPane = true,
                isTwoPane = false,
                route = Routes.SETTINGS,
                detailRoute = Routes.PROCESSING,
                detailChosen = false,
            ),
        )
        assertEquals(
            SettingsFoldAction.ReturnToTwoPane,
            resolveSettingsFoldAction(
                wasTwoPane = false,
                isTwoPane = true,
                route = Routes.MODELS_FILTERED,
                detailRoute = Routes.PROCESSING,
                detailChosen = false,
            ),
        )
    }

    @Test
    fun pf03TitleCtaAndPreviewRulesMatchEdgeCases() {
        val conv = Conversation(
            id = "c2",
            createdAt = 100L,
            title = "",
            summary = "",
            segments = emptyList(),
            source = null,
            sttBackend = null,
            llmBackend = null,
            topics = emptyList(),
            fragment = false,
            speakerNames = emptyMap(),
        )
        assertTrue(shouldShowTitlePromptCta(conv, Backend.SERVER))
        assertTrue(shouldShowTitlePromptCta(conv.copy(title = "Title"), Backend.DISABLED))
        assertFalse(shouldShowTitlePromptCta(conv.copy(title = "Title"), Backend.ON_DEVICE))

        val summary = ConversationSummary("s1", 10L, "", "", 1_000L, null, false, "Preview excerpt")
        assertEquals("Preview excerpt", conversationListSecondaryText(summary))
        assertEquals("Summary wins", conversationListSecondaryText(summary.copy(summary = "Summary wins")))
    }

    @Test
    fun narrowTwoPaneHistoryCollapsesToolbarActions() {
        assertFalse(shouldCollapseHistoryActions(inTwoPane = false, widthClass = WidthClass.COMPACT, paneWidthDp = 360f))
        assertTrue(shouldCollapseHistoryActions(inTwoPane = true, widthClass = WidthClass.MEDIUM))
        assertFalse(shouldCollapseHistoryActions(inTwoPane = true, widthClass = WidthClass.EXPANDED))
        assertTrue(shouldCollapseHistoryActions(inTwoPane = true, widthClass = WidthClass.EXPANDED, paneWidthDp = 380f))
        assertFalse(shouldCollapseHistoryActions(inTwoPane = true, widthClass = WidthClass.MEDIUM, paneWidthDp = 420f))
    }
}
