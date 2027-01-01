package org.libreomi.app.ui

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

    @Test
    fun adaptiveInfoDetectsOrientationTwoPaneAndLiveTwoColumn() {
        val phonePortrait = WindowAdaptiveInfo(412f, 915f)
        assertFalse(phonePortrait.isLandscape)
        assertFalse(phonePortrait.useTwoPane)
        assertFalse(phonePortrait.useLiveTwoColumn)

        val smallLandscape = WindowAdaptiveInfo(559f, 360f)
        assertTrue(smallLandscape.isLandscape)
        assertFalse(smallLandscape.useTwoPane)
        assertFalse(smallLandscape.useLiveTwoColumn)

        val widePhoneLandscape = WindowAdaptiveInfo(580f, 360f)
        assertTrue(widePhoneLandscape.isLandscape)
        assertEquals(WidthClass.COMPACT, widePhoneLandscape.widthClass)
        assertEquals(HeightClass.COMPACT, widePhoneLandscape.heightClass)
        assertFalse(widePhoneLandscape.useTwoPane)
        assertTrue(widePhoneLandscape.useLiveTwoColumn)

        val foldUnfolded = WindowAdaptiveInfo(760f, 820f)
        assertEquals(WidthClass.MEDIUM, foldUnfolded.widthClass)
        assertEquals(HeightClass.MEDIUM, foldUnfolded.heightClass)
        assertTrue(foldUnfolded.useTwoPane)
        assertTrue(foldUnfolded.useLiveTwoColumn)

        val tabletLandscape = WindowAdaptiveInfo(1280f, 800f)
        assertEquals(WidthClass.EXPANDED, tabletLandscape.widthClass)
        assertTrue(tabletLandscape.isLandscape)
        assertTrue(tabletLandscape.useTwoPane)
        assertTrue(tabletLandscape.useLiveTwoColumn)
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
