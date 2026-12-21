//! A small translation table (Korean and English). Everything the user reads goes through [`tr`].
//!
//! The language comes from the `language` setting ([`force_lang`]) or else from the system's
//! interface language (`LANG` on Linux, the display language on Windows): Korean (`ko_KR.UTF-8`,
//! `ko-KR`, `ko`) selects Korean, anything else English.

use std::sync::OnceLock;

/// A UI language.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    /// Korean.
    Ko,
    /// English.
    En,
}

/// One row of the table: key, Korean text, English text.
type Row = (&'static str, &'static str, &'static str);

/// All UI strings. A text containing `{}` is a template filled in with `str::replace`.
pub const TABLE: &[Row] = &[
    ("menu.file", "파일", "File"),
    ("menu.edit", "편집", "Edit"),
    ("menu.view", "보기", "View"),
    ("menu.go", "이동", "Go"),
    ("menu.tab", "탭", "Tab"),
    ("menu.window", "창", "Window"),
    ("menu.help", "도움말", "Help"),
    ("cmd.help.getting_started", "시작하기", "Getting Started"),
    ("cmd.help.shortcuts", "단축키", "Keyboard Shortcuts"),
    (
        "cmd.help.user_guide",
        "사용 안내(온라인)",
        "User Guide (online)",
    ),
    ("cmd.help.report_issue", "문제 알리기", "Report an Issue"),
    ("cmd.help.about", "refdesk 정보", "About refdesk"),
    ("help.tab.getting_started", "시작하기", "Getting Started"),
    ("help.tab.shortcuts", "단축키", "Keyboard Shortcuts"),
    (
        "help.open_failed",
        "브라우저를 열 수 없습니다. 주소: {url}",
        "Cannot open the browser. Address: {url}",
    ),
    ("help.col_command", "명령", "Command"),
    ("help.col_shortcut", "단축키", "Shortcut"),
    (
        "help.getting_started.heading",
        "refdesk 시작하기",
        "Getting started with refdesk",
    ),
    (
        "help.getting_started.intro",
        "다섯 단계면 refdesk 의 주요 기능을 써 볼 수 있습니다. 단추를 누르면 그 일을 바로 합니다.",
        "Five steps show the main features of refdesk. Each button does the step right away.",
    ),
    ("help.step.open.title", "폴더 열기", "Open a folder"),
    (
        "help.step.open.body",
        "문서(PDF·Markdown)가 든 폴더를 고릅니다. 왼쪽 사이드바의 탐색기에 그 폴더의 문서가 나타납니다.",
        "Choose a folder that contains documents (PDF or Markdown). They appear in the explorer in the left sidebar.",
    ),
    ("help.step.choose.title", "문서 고르기", "Choose a document"),
    (
        "help.step.choose.body",
        "탐색기에서 파일을 한 번 누르면 미리보기 탭으로, 두 번 누르면 계속 남는 탭으로 열립니다. 목차는 탐색기 아래에 나옵니다.",
        "Click a file in the explorer to open it in a preview tab; double-click to keep the tab open. The outline appears below the explorer.",
    ),
    ("help.step.links.title", "링크 미리 보기", "Preview a link"),
    (
        "help.step.links.body",
        "문서 안의 링크 위에 포인터를 잠시 올려 두면 목적지가 팝업으로 보입니다. 누르면 그곳으로 가고, Alt+← 로 돌아옵니다.",
        "Rest the pointer on a link in the document to see its target in a popup. Click to go there; Alt+← brings you back.",
    ),
    ("help.step.find.title", "찾기", "Search"),
    (
        "help.step.find.body",
        "사이드바의 검색 보기에 낱말을 입력하면 열린 모든 문서에서 찾습니다. 지금 문서 안에서만 찾으려면 Ctrl+F 를 누릅니다.",
        "Type a word in the search view of the sidebar to search every open document. Press Ctrl+F to search only the current document.",
    ),
    ("help.step.translate.title", "번역하기", "Translate"),
    (
        "help.step.translate.body",
        "번역 모드를 켠 뒤 단어 위에 포인터를 머무르게 하거나 글을 끌어 선택하면 번역이 팝업으로 뜹니다. 번역 엔진 설정은 사용 안내에 있습니다.",
        "Turn on translation mode, then rest the pointer on a word or drag over text to see a translation in a popup. The user guide explains how to set up a translation engine.",
    ),
    (
        "help.getting_started.shortcuts",
        "자주 쓰는 단축키",
        "Common shortcuts",
    ),
    ("help.open_guide", "전체 안내 열기", "Open the Full Guide"),
    ("help.show_shortcuts", "단축키 보기", "Show All Shortcuts"),
    ("help.shortcuts.heading", "단축키", "Keyboard shortcuts"),
    (
        "help.shortcuts.filter_hint",
        "명령 이름이나 키로 거르기",
        "Filter by command name or key",
    ),
    (
        "help.shortcuts.filter_label",
        "단축키 거르기",
        "Filter shortcuts",
    ),
    (
        "help.shortcuts.show_all",
        "단축키 없는 명령도 보기",
        "Show commands without a shortcut",
    ),
    (
        "help.shortcuts.none",
        "일치하는 명령이 없습니다",
        "No matching commands",
    ),
    ("help.about.version", "버전 {version}", "Version {version}"),
    (
        "help.about.description",
        "큰 기술 PDF와 Markdown 문서 여러 개를 나란히 읽고 비교하는 Linux 데스크톱 뷰어.",
        "A Linux desktop viewer for reading and comparing large technical PDFs and Markdown documents side by side.",
    ),
    (
        "help.about.license",
        "라이선스: {license}",
        "License: {license}",
    ),
    ("help.about.close", "닫기", "Close"),
    ("start.getting_started", "시작하기", "Getting started"),
    ("start.first_run", "처음이신가요?", "New to refdesk?"),
    ("start.first_run_button", "시작하기", "Getting Started"),
    ("cmd.window.new", "새 창", "New Window"),
    (
        "cmd.window.detach_tab",
        "새 창으로 분리",
        "Move Tab to New Window",
    ),
    (
        "cmd.window.merge_all",
        "모든 창 합치기",
        "Merge All Windows",
    ),
    ("cmd.window.close", "창 닫기", "Close Window"),
    ("window.move_to", "다른 창으로 이동", "Move to Window"),
    ("window.name", "창 {n} — {title}", "Window {n} — {title}"),
    ("window.title", "{title} — refdesk", "{title} — refdesk"),
    ("cmd.file.open", "파일 열기…", "Open File…"),
    ("cmd.file.open_folder", "폴더 열기…", "Open Folder…"),
    ("cmd.file.close_folder", "폴더 닫기", "Close Folder"),
    ("cmd.tab.close", "탭 닫기", "Close Tab"),
    ("cmd.tab.next", "다음 탭", "Next Tab"),
    ("cmd.tab.prev", "이전 탭", "Previous Tab"),
    ("cmd.tab.duplicate", "탭 복제", "Duplicate Tab"),
    ("cmd.tab.pin", "탭 고정", "Keep Tab Open"),
    (
        "cmd.tab.close_others",
        "다른 탭 모두 닫기",
        "Close Other Tabs",
    ),
    ("cmd.tab.split_right", "오른쪽으로 분할", "Split Right"),
    ("cmd.tab.split_down", "아래로 분할", "Split Down"),
    (
        "cmd.tab.focus_next_pane",
        "다음 분할 영역으로 이동",
        "Focus Next Pane",
    ),
    (
        "cmd.tab.reopen_closed",
        "닫은 탭 다시 열기",
        "Reopen Closed Tab",
    ),
    ("tab.nth", "{name} ({n})", "{name} ({n})"),
    ("dock.eject", "새 창으로 분리", "Move to New Window"),
    ("dock.hide_tab_bar", "탭 줄 숨기기", "Hide Tab Bar"),
    ("dock.show_tab_bar", "탭 줄 보이기", "Show Tab Bar"),
    (
        "dock.not_closable",
        "닫을 수 없는 탭이 있습니다",
        "Some tabs here cannot be closed",
    ),
    ("dock.close_all", "모든 탭 닫기", "Close All Tabs"),
    (
        "dock.close_all_hint",
        "Shift 를 누르거나 오른쪽 클릭하면 모든 탭을 닫습니다",
        "Hold Shift or right-click to close all tabs",
    ),
    ("dock.minimize", "접기", "Collapse"),
    (
        "dock.minimize_hint",
        "Shift 를 누르거나 오른쪽 클릭하면 접습니다",
        "Hold Shift or right-click to collapse",
    ),
    ("dock.expand", "펼치기", "Expand"),
    ("dock.add_tab", "탭 추가", "Add Tab"),
    ("cmd.edit.copy", "복사", "Copy"),
    (
        "cmd.edit.clear_search_history",
        "검색 기록 지우기",
        "Clear Search History",
    ),
    ("cmd.edit.find", "찾기…", "Find…"),
    ("cmd.edit.find_next", "다음 찾기", "Find Next"),
    ("cmd.edit.find_prev", "이전 찾기", "Find Previous"),
    (
        "cmd.edit.find_all",
        "모든 문서에서 찾기",
        "Find in All Documents",
    ),
    (
        "cmd.edit.find_all_next",
        "다음 검색 결과",
        "Next Search Result",
    ),
    (
        "cmd.edit.find_all_prev",
        "이전 검색 결과",
        "Previous Search Result",
    ),
    (
        "cmd.edit.find_all_clear",
        "모든 문서 찾기 지우기",
        "Clear Search in All Documents",
    ),
    (
        "cmd.edit.search_selection",
        "이 텍스트로 검색",
        "Search for This Text",
    ),
    (
        "cmd.edit.translate_selection",
        "선택한 글 번역",
        "Translate Selection",
    ),
    ("cmd.edit.translate", "번역", "Translate"),
    ("cmd.edit.capture_region", "영역 캡처", "Capture Area"),
    (
        "cmd.edit.capture_page",
        "현재 쪽 캡처",
        "Capture Current Page",
    ),
    (
        "shot.hint",
        "끌어서 영역 선택 · Esc 취소",
        "Drag to select an area · Esc to cancel",
    ),
    ("shot.size", "{w} × {h} px", "{w} × {h} px"),
    ("shot.working", "캡처하는 중…", "Capturing…"),
    (
        "shot.copied",
        "캡처해 복사함 {w} × {h}",
        "Captured and copied {w} × {h}",
    ),
    (
        "shot.copy_failed",
        "캡처했지만 복사하지 못함 ({err}) {w} × {h}",
        "Captured, but could not copy ({err}) {w} × {h}",
    ),
    ("shot.failed", "캡처하지 못함: {}", "Could not capture: {}"),
    ("shot.save", "저장", "Save"),
    ("shot.saving", "저장하는 중…", "Saving…"),
    ("shot.saved", "저장함: {}", "Saved: {}"),
    (
        "shot.save_failed",
        "저장하지 못함: {}",
        "Could not save: {}",
    ),
    ("cmd.edit.capture_series", "연속 캡처", "Capture Series"),
    (
        "cmd.edit.capture_folder_pick",
        "캡처 폴더 선택…",
        "Choose Capture Folder…",
    ),
    (
        "cmd.edit.capture_folder_open",
        "캡처 폴더 열기",
        "Open Capture Folder",
    ),
    ("menu.capture_format", "캡처 형식", "Capture Format"),
    ("menu.capture_settings", "캡처 설정", "Capture Settings"),
    (
        "shot.series_hint",
        "연속 캡처 · {n}장 저장 · Esc 로 끝",
        "Capture series · {n} saved · Esc to end",
    ),
    (
        "dialog.capture_folder_title",
        "캡처 폴더 선택",
        "Choose the capture folder",
    ),
    (
        "status.capture_format",
        "캡처 형식: {}",
        "Capture format: {}",
    ),
    (
        "status.capture_folder",
        "캡처 폴더: {}",
        "Capture folder: {}",
    ),
    (
        "status.capture_folder_failed",
        "캡처 폴더를 열지 못함: {}",
        "Could not open the capture folder: {}",
    ),
    ("find.history_label", "검색 기록", "Search history"),
    (
        "find.history_hint",
        "검색 기록 (↑ ↓)",
        "Search history (↑ ↓)",
    ),
    (
        "find.history_none",
        "검색 기록이 없습니다",
        "No search history",
    ),
    ("find.history_remove", "이 항목 지우기", "Remove this entry"),
    (
        "find.history_clear",
        "검색 기록 지우기",
        "Clear Search History",
    ),
    (
        "status.search_history_cleared",
        "검색 기록을 지웠습니다",
        "Search history cleared",
    ),
    ("find.hint", "문서에서 찾기", "Find in document"),
    (
        "cmd.edit.find_in_chapter",
        "지금 장에서 찾기",
        "Find in This Chapter",
    ),
    ("cmd.edit.copy_location", "위치 복사", "Copy Location"),
    ("cmd.edit.copy_citation", "인용 복사", "Copy Citation"),
    (
        "cmd.edit.copy_section_text",
        "지금 절의 글 복사",
        "Copy Section Text",
    ),
    (
        "cmd.edit.copy_chapter_text",
        "지금 장의 글 복사",
        "Copy Chapter Text",
    ),
    ("status.copied_text", "복사함: {}", "Copied: {}"),
    (
        "status.range_copied",
        "{title} — {chars}자 복사",
        "{title} — {chars} characters copied",
    ),
    (
        "status.range_copied_pages",
        "{title} — {chars}자 복사 ({pages}쪽)",
        "{title} — {chars} characters copied ({pages} pages)",
    ),
    (
        "status.range_empty",
        "{title} — 복사할 글이 없습니다",
        "{title} — no text to copy",
    ),
    (
        "status.no_section",
        "지금 위치에는 목차의 절이 없습니다",
        "There is no section of the table of contents here",
    ),
    (
        "toc.copy_section_text",
        "이 절의 글 복사",
        "Copy Text of This Section",
    ),
    ("find.scope", "범위", "Scope"),
    ("find.scope_label", "찾기 범위", "Search scope"),
    (
        "find.scope_hint",
        "찾을 범위를 고릅니다 (문서 전체, 지금 장·절)",
        "Choose where to search (whole document, this chapter or section)",
    ),
    (
        "find.scope_no_outline",
        "이 문서에는 목차가 없어 범위를 나눌 수 없습니다",
        "This document has no table of contents to take a scope from",
    ),
    ("find.scope_all", "문서 전체", "Whole document"),
    ("find.scope_chip", "범위: {}", "Scope: {}"),
    (
        "find.scope_clear_label",
        "찾기 범위 풀기",
        "Clear search scope",
    ),
    (
        "find.scope_clear_hint",
        "문서 전체에서 찾기",
        "Search the whole document",
    ),
    ("find.count", "{n} / {total}", "{n} / {total}"),
    (
        "find.count_searching",
        "{n} / {total}… {percent}%",
        "{n} / {total}… {percent}%",
    ),
    ("find.none", "일치 없음", "No match"),
    (
        "find.prev",
        "이전 일치 (Shift+Enter)",
        "Previous match (Shift+Enter)",
    ),
    ("find.next", "다음 일치 (Enter)", "Next match (Enter)"),
    ("find.case", "대소문자 구분", "Match case"),
    ("find.word", "단어 단위", "Whole word"),
    ("find.word_label", "단어", "Word"),
    ("find.regex", "정규식", "Regular expression"),
    ("find.list", "목록", "List"),
    (
        "find.list_hint",
        "결과 목록 켜기/끄기",
        "Show or hide the result list",
    ),
    ("find.close", "닫기 (Esc)", "Close (Esc)"),
    (
        "find.wrapped_start",
        "처음부터 다시 찾습니다",
        "Continued from the start",
    ),
    (
        "find.wrapped_end",
        "끝에서부터 다시 찾습니다",
        "Continued from the end",
    ),
    (
        "find.regex_error",
        "정규식 오류: {}",
        "Invalid regular expression: {}",
    ),
    ("find.results_title", "검색 결과", "Search results"),
    (
        "find.results_empty",
        "찾을 글을 입력하세요",
        "Type the text to find",
    ),
    ("find.match_count", "{n}건", "{n}"),
    (
        "gsearch.hint",
        "열린 모든 문서에서 찾기",
        "Find in all open documents",
    ),
    ("gsearch.clear", "지우기", "Clear"),
    (
        "gsearch.summary",
        "문서 {docs}개에서 {n}건",
        "{n} results in {docs} documents",
    ),
    (
        "gsearch.summary_one_doc",
        "문서 {docs}개에서 {n}건",
        "{n} results in {docs} document",
    ),
    (
        "gsearch.summary_one",
        "문서 {docs}개에서 {n}건",
        "{n} result in {docs} document",
    ),
    (
        "gsearch.searching",
        "(찾는 중 {percent}%)",
        "(searching {percent}%)",
    ),
    (
        "gsearch.searching_alone",
        "찾는 중 {percent}%",
        "Searching {percent}%",
    ),
    ("gsearch.none", "결과 없음", "No results"),
    (
        "gsearch.no_docs",
        "열린 문서가 없습니다",
        "No open documents",
    ),
    (
        "gsearch.truncated",
        "일부 문서는 결과가 너무 많아 잘렸습니다",
        "Some documents have too many results; their lists are cut short",
    ),
    ("gsearch.head", "{name}, {n}건", "{name}, {n} results"),
    ("gsearch.head_one", "{name}, {n}건", "{name}, {n} result"),
    ("sidebar.files", "파일", "Files"),
    ("sidebar.search", "검색", "Search"),
    ("sidebar.pages", "쪽", "Pages"),
    ("sidebar.pages_hint", "쪽 썸네일", "Page thumbnails"),
    (
        "cmd.view.show_pages",
        "쪽 썸네일 보기",
        "Show Page Thumbnails",
    ),
    (
        "pages.no_doc",
        "쪽을 보일 문서가 없습니다",
        "No document to show pages of",
    ),
    ("pages.loading", "문서를 읽는 중…", "Loading the document…"),
    ("pages.smaller", "썸네일 작게", "Smaller thumbnails"),
    ("pages.larger", "썸네일 크게", "Larger thumbnails"),
    (
        "pages.only_matches",
        "검색 결과가 있는 쪽만",
        "Only pages with results",
    ),
    (
        "pages.only_matches_doc",
        "이 문서에서 찾은 결과가 있는 쪽만 보이고, 쪽마다 건수가 붙습니다",
        "Shows only the pages with results of this document's search, with their counts",
    ),
    (
        "pages.only_matches_all",
        "모든 문서 찾기의 이 문서 결과가 있는 쪽만 보이고, 쪽마다 건수가 붙습니다",
        "Shows only the pages with results of the search in all documents, with their counts",
    ),
    (
        "pages.only_matches_none",
        "이 문서에 검색 결과가 없습니다. 문서 안에서 찾거나 모든 문서에서 찾으면 켤 수 있습니다",
        "No search results in this document. Search in it or in all documents to use this",
    ),
    ("pages.item_count", "{page}, {n}건", "{page}, {n} results"),
    (
        "pages.item_count_one",
        "{page}, {n}건",
        "{page}, {n} result",
    ),
    ("sidebar.search_count", "검색 ({n})", "Search ({n})"),
    (
        "sidebar.files_hint",
        "탐색기와 목차 (Ctrl+Shift+E)",
        "Explorer and contents (Ctrl+Shift+E)",
    ),
    (
        "sidebar.search_hint",
        "열린 모든 문서에서 찾기 (Ctrl+Shift+F)",
        "Find in all open documents (Ctrl+Shift+F)",
    ),
    ("sidebar.marks", "표시", "Marks"),
    (
        "sidebar.marks_hint",
        "책갈피, 마크, 하이라이트",
        "Bookmarks, marks and highlights",
    ),
    ("cmd.edit.add_bookmark", "책갈피 추가", "Add Bookmark"),
    ("cmd.edit.next_bookmark", "다음 책갈피", "Next Bookmark"),
    ("cmd.edit.prev_bookmark", "이전 책갈피", "Previous Bookmark"),
    ("cmd.edit.set_mark", "마크 찍기", "Set Mark"),
    ("cmd.edit.go_to_mark", "마크로 가기", "Go to Mark"),
    (
        "cmd.edit.highlight",
        "선택한 글 하이라이트",
        "Highlight Selection",
    ),
    (
        "cmd.edit.next_highlight",
        "다음 하이라이트",
        "Next Highlight",
    ),
    (
        "cmd.edit.prev_highlight",
        "이전 하이라이트",
        "Previous Highlight",
    ),
    (
        "cmd.edit.copy_highlights",
        "지금 문서의 하이라이트 모두 복사",
        "Copy All Highlights of This Document",
    ),
    ("cmd.view.show_marks", "표시 보기", "Show Marks"),
    ("marks.scope_doc", "이 문서", "This document"),
    ("marks.scope_all", "모든 문서", "All documents"),
    ("marks.filter", "거르기", "Filter"),
    ("marks.only_color", "{}만", "Only {}"),
    (
        "marks.no_doc",
        "표시를 보일 문서가 없습니다",
        "No document to show marks of",
    ),
    ("marks.section_bookmarks", "책갈피 ({n})", "Bookmarks ({n})"),
    (
        "marks.section_highlights",
        "하이라이트 ({n})",
        "Highlights ({n})",
    ),
    (
        "marks.a11y_bookmark",
        "책갈피: {name}, {page}쪽",
        "Bookmark: {name}, p. {page}",
    ),
    (
        "marks.a11y_mark",
        "마크 {letter}, {page}",
        "Mark {letter}, {page}",
    ),
    (
        "marks.a11y_highlight",
        "하이라이트 ({color}): {text}, {page}쪽",
        "Highlight ({color}): {text}, p. {page}",
    ),
    ("marks.a11y_note", "메모: {}", "Note: {}"),
    ("marks.page_name", "p. {}", "p. {}"),
    ("marks.edit_name", "책갈피 이름", "Bookmark name"),
    ("marks.edit_note", "메모", "Note"),
    ("marks.menu.highlight", "하이라이트", "Highlight"),
    ("marks.menu.change_color", "색 바꾸기", "Change Color"),
    ("marks.menu.note", "메모…", "Note…"),
    ("marks.menu.edit_note", "메모 고치기", "Edit Note"),
    ("marks.menu.copy_text", "글 복사", "Copy Text"),
    ("marks.menu.remove", "지우기", "Remove"),
    ("marks.menu.rename", "이름 바꾸기", "Rename"),
    ("marks.color.yellow", "노랑", "yellow"),
    ("marks.color.green", "초록", "green"),
    ("marks.color.blue", "파랑", "blue"),
    ("marks.color.pink", "분홍", "pink"),
    ("marks.color.orange", "주황", "orange"),
    (
        "marks.press_letter",
        "마크: 글자를 누르세요",
        "Mark: press a letter",
    ),
    ("marks.mark_name", "마크 {}", "Mark {}"),
    (
        "marks.no_mark",
        "마크 {} 가 없습니다",
        "There is no mark {}",
    ),
    (
        "marks.no_more_bookmarks",
        "그쪽으로 책갈피가 더 없습니다",
        "No more bookmarks that way",
    ),
    (
        "marks.no_more_highlights",
        "그쪽으로 하이라이트가 더 없습니다",
        "No more highlights that way",
    ),
    (
        "marks.copy_entry",
        "[p. {page}] {text}",
        "[p. {page}] {text}",
    ),
    ("marks.copy_note", "    메모: {}", "    Note: {}"),
    (
        "marks.copied_all",
        "하이라이트 {}개를 복사함",
        "Copied {} highlights",
    ),
    ("sel.copied", "복사됨 ({} 글자)", "Copied ({} characters)"),
    ("cmd.view.zoom_in", "확대", "Zoom In"),
    ("cmd.view.zoom_out", "축소", "Zoom Out"),
    ("cmd.view.zoom_reset", "100%", "Actual Size"),
    ("cmd.view.fit_width", "폭 맞춤", "Fit Width"),
    ("cmd.view.fit_page", "쪽 맞춤", "Fit Page"),
    (
        "cmd.view.scroll_faster",
        "스크롤 속도 높이기",
        "Increase Scroll Speed",
    ),
    (
        "cmd.view.scroll_slower",
        "스크롤 속도 낮추기",
        "Decrease Scroll Speed",
    ),
    ("menu.scroll_speed", "스크롤 속도", "Scroll Speed"),
    (
        "menu.scroll_speed_default",
        "기본값으로",
        "Reset to Default",
    ),
    ("status.scroll_speed", "스크롤 속도 {}", "Scroll speed {}"),
    ("cmd.view.translate_mode", "번역 모드", "Translation Mode"),
    ("menu.translate_model", "번역 모델", "Translation Model"),
    ("menu.translate_model_loading", "불러오는 중…", "Loading…"),
    (
        "menu.translate_model_failed",
        "목록을 받지 못했습니다: {}",
        "Could not get the list: {}",
    ),
    (
        "menu.translate_model_empty",
        "서버에 모델이 없습니다",
        "The server has no models",
    ),
    (
        "menu.translate_model_config",
        "설정 파일의 모델로",
        "Use the Model of the Settings File",
    ),
    (
        "menu.translate_model_refresh",
        "목록 새로 고침",
        "Refresh the List",
    ),
    ("status.translate_on", "번역 모드 켬", "Translation mode on"),
    (
        "status.translate_off",
        "번역 모드 끔",
        "Translation mode off",
    ),
    (
        "status.translate_model",
        "번역 모델: {}",
        "Translation model: {}",
    ),
    ("translate.button", "번역", "Translate"),
    ("translate.button_on", "번역: 켜짐", "Translate: on"),
    ("translate.button_off", "번역: 꺼짐", "Translate: off"),
    (
        "translate.tooltip",
        "모델: {model}\n백엔드: {backend} ({endpoint})",
        "Model: {model}\nBackend: {backend} ({endpoint})",
    ),
    (
        "translate.loading_model",
        "모델 준비 중…",
        "Preparing the model…",
    ),
    (
        "translate.local_fallback_active",
        "로컬 대체 모델 사용 중",
        "Using the local fallback model",
    ),
    ("translate.unavailable", "사용 불가", "Unavailable"),
    ("translate.working", "번역 중…", "Translating…"),
    (
        "translate.truncated",
        "앞부분만 번역했습니다",
        "Only the beginning was translated",
    ),
    ("translate.copy", "복사", "Copy"),
    ("translate.close", "닫기", "Close"),
    (
        "translate.err.unreachable_ollama",
        "번역 서버에 닿지 않습니다. Ollama 가 실행 중인지 확인하세요 ({endpoint})",
        "Cannot reach the translation server. Check that Ollama is running ({endpoint})",
    ),
    (
        "translate.err.unreachable_openai",
        "번역 서버에 닿지 않습니다. 서버가 실행 중인지 확인하세요 ({endpoint})",
        "Cannot reach the translation server. Check that the server is running ({endpoint})",
    ),
    (
        "translate.err.model_missing_ollama",
        "모델 {model} 이 없습니다. 터미널에서 받으세요: ollama pull {model}",
        "The model {model} is not installed. Get it in a terminal: ollama pull {model}",
    ),
    (
        "translate.err.model_missing_openai",
        "서버에 모델 {model} 이 없습니다. 서버에 올리거나 보기 ▸ 번역 모델에서 고르세요",
        "The server has no model {model}. Load it on the server or pick one in View ▸ Translation Model",
    ),
    (
        "translate.err.missing_api_key",
        "환경 변수 {name} 가 설정되지 않았습니다",
        "The environment variable {name} is not set",
    ),
    (
        "translate.err.fallback",
        "번역 서버에 연결할 수 없어 로컬 모델로 전환하려 했지만 실패했습니다.\n서버: {server}\n로컬 모델: {local}\n{install}",
        "The translation server is unavailable and the local fallback failed.\nServer: {server}\nLocal model: {local}\n{install}",
    ),
    (
        "translate.install_model",
        "기본 모델은 보기 ▸ 번역 모델 ▸ 모델 받기… 에서 받을 수 있습니다.",
        "Download the default model with View ▸ Translation Model ▸ Download a Model….",
    ),
    (
        "translate.err.http",
        "번역 서버 오류 {status}: {message}",
        "Translation server error {status}: {message}",
    ),
    (
        "translate.err.protocol",
        "번역 서버의 응답을 읽을 수 없습니다: {message}",
        "Cannot read the answer of the translation server: {message}",
    ),
    ("translate.err.cancelled", "취소됨", "Cancelled"),
    (
        "translate.err.model_missing_embedded",
        "모델 파일이 없습니다({model}). 보기 ▸ 번역 모델 ▸ 모델 받기… 로 받거나, 모델 파일(.gguf)을 {endpoint} 에 두세요",
        "No model file ({model}). Download one with View ▸ Translation Model ▸ Download a Model…, or put a model file (.gguf) in {endpoint}",
    ),
    (
        "translate.err.not_built",
        "이 실행 파일에는 내장 번역 엔진이 들어 있지 않습니다. cargo build --features embedded-vulkan 으로 빌드하세요",
        "This executable has no embedded translation engine. Build it with cargo build --features embedded-vulkan",
    ),
    (
        "translate.err.engine",
        "모델을 읽지 못했습니다: {message}",
        "Could not load the model: {message}",
    ),
    (
        "translate.tooltip_embedded",
        "모델 파일: {model}\n엔진: 내장 (llama.cpp)\n모델 폴더: {dir}",
        "Model file: {model}\nEngine: embedded (llama.cpp)\nModels folder: {dir}",
    ),
    ("translate.pretranslated", "미리 번역됨", "Translated ahead"),
    (
        "translate.download_model",
        "모델 받기…",
        "Download a Model…",
    ),
    // The model download (WP-107, TR-20 ~ 23).
    (
        "cmd.view.translate_model_download",
        "모델 받기…",
        "Download a Model…",
    ),
    (
        "download.title",
        "번역 모델 받기",
        "Download a Translation Model",
    ),
    ("download.size", "크기: {size}", "Size: {size}"),
    ("download.source", "출처:", "Source:"),
    ("download.license", "라이선스:", "License:"),
    (
        "download.third_party",
        "refdesk 에 포함되지 않은 제3자 모델입니다. 받으면 위 라이선스(약관)에 동의하는 것입니다. 모델은 이 PC 가 출처에서 직접 받습니다.",
        "This is a third-party model that is not part of refdesk. Downloading it means that you accept its license above. Your PC downloads it directly from the source.",
    ),
    (
        "download.folder",
        "모델 폴더: {dir}",
        "Models folder: {dir}",
    ),
    ("download.free", "남은 공간: {free}", "Free space: {free}"),
    (
        "download.no_folder",
        "모델 폴더를 정할 수 없습니다",
        "There is no models folder",
    ),
    (
        "download.not_built",
        "이 실행 파일에는 내장 번역 엔진이 없어 받은 모델을 쓰지 못합니다.",
        "This executable has no embedded translation engine, so it cannot use the model.",
    ),
    (
        "download.no_space",
        "디스크 공간이 모자랍니다: {need} 이 필요하고 {free} 남았습니다.",
        "Not enough disk space: {need} needed, {free} free.",
    ),
    (
        "download.resume",
        "이어서 받습니다({done} 받음).",
        "The download continues ({done} already there).",
    ),
    (
        "download.present",
        "이미 받았습니다.",
        "Already downloaded.",
    ),
    (
        "download.unverified",
        "모델 폴더에 같은 이름의 다른 파일이 있습니다: {path}. 그 파일을 옮기거나 지운 뒤 다시 받으세요.",
        "Another file of the same name is in the models folder: {path}. Move or delete it, then download again.",
    ),
    ("download.agree", "동의하고 받기", "Accept and Download"),
    ("download.cancel", "취소", "Cancel"),
    ("download.close", "닫기", "Close"),
    ("download.open_folder", "폴더 열기", "Open Folder"),
    ("download.stop", "멈추기", "Stop"),
    (
        "download.keeps_going",
        "창을 닫아도 받기는 계속됩니다.",
        "The download goes on when this window is closed.",
    ),
    (
        "download.status.checking",
        "번역 모델 받기 준비 중…",
        "Preparing the model download…",
    ),
    (
        "download.status.running",
        "번역 모델 받는 중 {percent}% · {done} / {total}",
        "Downloading the translation model {percent}% · {done} / {total}",
    ),
    (
        "download.status.verifying",
        "받은 파일 확인 중…",
        "Checking the downloaded file…",
    ),
    (
        "download.done",
        "번역 모델을 받았습니다",
        "The translation model was downloaded",
    ),
    (
        "download.stopped",
        "모델 받기를 멈췄습니다.",
        "The model download stopped.",
    ),
    ("download.status.stopping", "멈추는 중…", "Stopping…"),
    (
        "download.finished",
        "받았습니다. 바로 번역에 씁니다.",
        "Downloaded. Translation uses it right away.",
    ),
    (
        "download.busy",
        "다른 refdesk 창이 이 모델을 받고 있습니다. 그 창에서 받기가 끝나기를 기다리세요.",
        "Another refdesk window is downloading this model. Wait for it to finish there.",
    ),
    (
        "download.err.resume",
        "서버가 받다 만 곳부터 이어 주지 않았습니다(HTTP {status}). 계속 이러면 모델 폴더의 .part 파일을 지우고 다시 받으세요",
        "the server did not continue where the download stopped (HTTP {status}); if this keeps happening, delete the .part file in the models folder and download again",
    ),
    (
        "download.failed",
        "번역 모델을 받지 못했습니다: {reason}",
        "Could not download the translation model: {reason}",
    ),
    (
        "download.again_resumes",
        "다시 받으면 이어서 받습니다.",
        "Downloading again continues where it stopped.",
    ),
    (
        "download.err.network",
        "연결 문제({message})",
        "a connection problem ({message})",
    ),
    (
        "download.err.http",
        "서버가 HTTP {status} 로 답했습니다",
        "the server answered HTTP {status}",
    ),
    (
        "download.err.size",
        "받은 파일의 크기가 다릅니다({got} 바이트, {expected} 바이트여야 함). 받은 파일은 지웠습니다",
        "the file has the wrong size ({got} bytes instead of {expected}); it was removed",
    ),
    (
        "download.err.hash",
        "받은 파일의 SHA-256 이 맞지 않습니다. 받은 파일은 지웠습니다",
        "the file does not match its SHA-256 checksum; it was removed",
    ),
    (
        "download.err.io",
        "모델 폴더에 쓸 수 없습니다({message})",
        "cannot write the models folder ({message})",
    ),
    (
        "cmd.view.pretranslate",
        "백그라운드 번역",
        "Background Translation",
    ),
    (
        "cmd.view.pretranslate_clear",
        "미리 번역한 것 지우기",
        "Clear Translations Made Ahead",
    ),
    (
        "pretranslate.project_only",
        "프로젝트에서만 쓸 수 있습니다",
        "Available in projects only",
    ),
    (
        "pretranslate.label",
        "번역 준비 {}%",
        "Translating ahead {}%",
    ),
    ("pretranslate.label_plain", "번역 준비", "Translating ahead"),
    (
        "pretranslate.label_blocked",
        "번역 준비 막힘",
        "Translating ahead: blocked",
    ),
    (
        "pretranslate.label_done",
        "번역 준비 끝",
        "Translated ahead: all done",
    ),
    ("pretranslate.short_paused", "일시 정지", "paused"),
    ("pretranslate.short_battery", "배터리", "on battery"),
    ("pretranslate.short_foreground", "대기", "waiting"),
    ("pretranslate.state_preparing", "준비 중", "getting ready"),
    ("pretranslate.state_running", "번역 중", "running"),
    ("pretranslate.state_paused", "일시 정지", "paused"),
    (
        "pretranslate.state_battery",
        "배터리 사용 중이라 멈춤",
        "stopped while on battery",
    ),
    (
        "pretranslate.state_foreground",
        "앞의 번역을 기다림",
        "waiting for your translation",
    ),
    ("pretranslate.state_blocked", "막힘: {}", "blocked: {}"),
    ("pretranslate.state_done", "모두 끝남", "all done"),
    (
        "pretranslate.tip_pages",
        "{doc} — {done} / {total}쪽",
        "{doc} — {done} / {total} pages",
    ),
    (
        "pretranslate.tip_rate",
        "초당 문장 {}개",
        "{} sentences a second",
    ),
    ("pretranslate.tip_left", "남은 시간 {}", "{} left"),
    ("pretranslate.tip_state", "상태: {}", "State: {}"),
    (
        "pretranslate.tip_project",
        "프로젝트: 문서 {total}개 중 {done}개 끝남",
        "Project: {done} of {total} documents done",
    ),
    (
        "pretranslate.tip_click_pause",
        "누르면 일시 정지",
        "Click to pause",
    ),
    (
        "pretranslate.tip_click_resume",
        "누르면 다시 시작",
        "Click to resume",
    ),
    (
        "pretranslate.eta_under_minute",
        "1분 미만",
        "less than a minute",
    ),
    ("pretranslate.eta_minutes", "약 {m}분", "about {m} min"),
    (
        "pretranslate.eta_hours",
        "약 {h}시간 {m}분",
        "about {h} h {m} min",
    ),
    (
        "pretranslate.clear_title",
        "미리 번역한 것을 지울까요?",
        "Clear the translations made ahead?",
    ),
    (
        "pretranslate.clear_body",
        "이 프로젝트에서 미리 번역해 둔 것을 모두 지웁니다(모든 모델의 것). 백그라운드 번역이 켜져 있으면 처음부터 다시 번역합니다.",
        "All translations made ahead in this project are removed (those of every model). If background translation is on, it starts over.",
    ),
    ("pretranslate.clear_yes", "지우기", "Clear"),
    ("pretranslate.clear_no", "취소", "Cancel"),
    (
        "status.pretranslate_on",
        "백그라운드 번역 켬",
        "Background translation on",
    ),
    (
        "status.pretranslate_off",
        "백그라운드 번역 끔",
        "Background translation off",
    ),
    (
        "status.pretranslate_cleared",
        "미리 번역한 것을 지웠습니다",
        "Translations made ahead cleared",
    ),
    (
        "cmd.view.toggle_page_colors",
        "쪽 색 바꾸기",
        "Toggle Page Colors",
    ),
    ("cmd.view.cycle_theme", "테마 바꾸기", "Switch Theme"),
    ("menu.theme", "테마", "Theme"),
    ("menu.page_colors", "쪽 색", "Page Colors"),
    ("theme.system", "시스템 따름", "Follow System"),
    ("theme.light", "밝게", "Light"),
    ("theme.dark", "어둡게", "Dark"),
    ("page_colors.original", "원래대로", "Original"),
    ("page_colors.dark", "어둡게", "Dark"),
    ("page_colors.follow_theme", "테마 따름", "Follow Theme"),
    ("status.theme", "테마: {}", "Theme: {}"),
    ("status.page_colors", "쪽 색: {}", "Page colors: {}"),
    ("cmd.app.quit", "종료", "Quit"),
    (
        "cmd.view.toggle_toc",
        "사이드바 켜기/끄기",
        "Toggle Sidebar",
    ),
    ("cmd.view.show_explorer", "탐색기 보기", "Show Explorer"),
    (
        "cmd.view.toggle_explorer_section",
        "탐색기 구역 켜기/끄기",
        "Toggle Explorer Section",
    ),
    (
        "cmd.view.toggle_outline_section",
        "목차 구역 켜기/끄기",
        "Toggle Contents Section",
    ),
    (
        "cmd.view.refresh_explorer",
        "탐색기 새로 고침",
        "Refresh Explorer",
    ),
    (
        "cmd.view.toggle_breadcrumb",
        "절 경로 표시 켜기/끄기",
        "Toggle Section Path",
    ),
    ("cmd.diff.start", "문서 비교…", "Compare Documents…"),
    ("cmd.diff.next_change", "다음 변경", "Next Change"),
    ("cmd.diff.prev_change", "이전 변경", "Previous Change"),
    ("cmd.diff.toggle_changes", "변경 목록 패널", "Change List"),
    ("toc.title", "목차", "Contents"),
    ("toc.filter_hint", "목차 필터", "Filter contents"),
    (
        "toc.no_document",
        "목차를 보려면 문서를 여세요.",
        "Open a document to see its contents.",
    ),
    (
        "toc.empty",
        "이 문서에는 목차가 없습니다",
        "This document has no table of contents",
    ),
    (
        "toc.no_match",
        "일치하는 항목이 없습니다",
        "No matching entries",
    ),
    ("toc.open_new_tab", "새 탭에서 열기", "Open in New Tab"),
    ("toc.open_split", "옆 분할에서 열기", "Open in Split Beside"),
    ("toc.copy_title", "제목 복사", "Copy Title"),
    ("toc.expand_all", "모두 펼치기", "Expand All"),
    ("toc.collapse_all", "모두 접기", "Collapse All"),
    ("explorer.title", "탐색기", "Explorer"),
    (
        "explorer.no_folder",
        "열린 폴더가 없습니다",
        "No folder is open",
    ),
    ("explorer.open_folder", "폴더 열기", "Open Folder"),
    (
        "explorer.filter_hint",
        "파일 이름 거르기",
        "Filter file names",
    ),
    (
        "explorer.scanning",
        "폴더를 읽는 중…",
        "Reading the folder…",
    ),
    (
        "explorer.empty",
        "이 폴더에는 문서(PDF·Markdown)가 없습니다",
        "This folder has no documents (PDF, Markdown)",
    ),
    (
        "explorer.truncated",
        "항목이 너무 많아 일부만 보입니다",
        "Too many entries: only some are shown",
    ),
    (
        "explorer.failed",
        "폴더를 읽을 수 없습니다: {}",
        "Cannot read the folder: {}",
    ),
    ("explorer.retry", "다시 시도", "Try Again"),
    (
        "explorer.no_match",
        "일치하는 파일이 없습니다",
        "No matching files",
    ),
    ("explorer.refresh", "새로 고침", "Refresh"),
    (
        "explorer.refresh_manual",
        "새로 고침 (이 폴더는 자동으로 갱신되지 않습니다)",
        "Refresh (this folder is not updated automatically)",
    ),
    ("explorer.collapse_all", "모두 접기", "Collapse All"),
    ("explorer.menu.open", "열기", "Open"),
    (
        "explorer.menu.open_background",
        "새 탭에서 열기(뒤에서)",
        "Open in Background Tab",
    ),
    (
        "explorer.menu.open_split",
        "옆 분할에서 열기",
        "Open in Split Beside",
    ),
    (
        "explorer.menu.open_window",
        "새 창에서 열기",
        "Open in New Window",
    ),
    (
        "explorer.menu.pick_compare",
        "비교 대상으로 선택",
        "Select for Compare",
    ),
    (
        "explorer.menu.compare_picked",
        "선택한 것과 비교",
        "Compare with Selected",
    ),
    (
        "explorer.menu.compare_current",
        "지금 문서와 비교",
        "Compare with Current Document",
    ),
    ("explorer.menu.copy_path", "경로 복사", "Copy Path"),
    (
        "explorer.menu.copy_relative",
        "상대 경로 복사",
        "Copy Relative Path",
    ),
    (
        "explorer.menu.reveal",
        "파일 관리자에서 보기",
        "Show in File Manager",
    ),
    ("explorer.menu.expand", "펼치기", "Expand"),
    ("explorer.menu.collapse", "접기", "Collapse"),
    (
        "explorer.menu.expand_all",
        "하위 모두 펼치기",
        "Expand All Below",
    ),
    (
        "explorer.picked",
        "비교 대상으로 선택됨",
        "Selected for comparison",
    ),
    ("explorer.copied", "복사했습니다: {}", "Copied: {}"),
    (
        "explorer.reveal_failed",
        "파일 관리자를 열 수 없습니다: {}",
        "Cannot open the file manager: {}",
    ),
    ("cmd.file.new_project", "새 프로젝트…", "New Project…"),
    ("cmd.file.open_project", "프로젝트 열기…", "Open Project…"),
    ("cmd.file.import", "문서 가져오기…", "Import Documents…"),
    (
        "cmd.file.import_folder",
        "폴더에서 가져오기…",
        "Import from Folder…",
    ),
    (
        "cmd.file.import_paste",
        "붙여넣어 가져오기",
        "Import from Clipboard",
    ),
    (
        "cmd.file.project_trash",
        "프로젝트 휴지통 보기",
        "Show Project Trash",
    ),
    (
        "cmd.file.rename_project",
        "프로젝트 이름 바꾸기…",
        "Rename Project…",
    ),
    (
        "project.rename.title",
        "프로젝트 이름 바꾸기",
        "Rename Project",
    ),
    ("project.rename.ok", "바꾸기", "Rename"),
    (
        "explorer.import_button",
        "문서 가져오기",
        "Import Documents",
    ),
    (
        "explorer.import_tip",
        "문서(PDF·Markdown)를 이 프로젝트로 가져옵니다",
        "Import documents (PDF, Markdown) into this project",
    ),
    (
        "explorer.project_empty",
        "이 프로젝트에는 아직 문서가 없습니다",
        "This project has no documents yet",
    ),
    (
        "explorer.import_first",
        "문서 가져오기…",
        "Import Documents…",
    ),
    (
        "explorer.paste_hint",
        "파일 관리자에서 복사한 파일을 Ctrl+V 로 붙여 넣어도 됩니다",
        "You can also paste files copied in the file manager with Ctrl+V",
    ),
    ("explorer.new_folder_label", "새 폴더:", "New folder:"),
    ("explorer.rename_label", "새 이름:", "New name:"),
    (
        "explorer.menu.import_here",
        "여기로 가져오기…",
        "Import Here…",
    ),
    (
        "explorer.menu.import_folder",
        "폴더째 가져오기…",
        "Import a Folder Here…",
    ),
    ("explorer.menu.new_folder", "새 폴더", "New Folder"),
    ("explorer.menu.rename", "이름 바꾸기", "Rename"),
    (
        "explorer.menu.trash",
        "프로젝트에서 지우기",
        "Remove from Project",
    ),
    ("project.cancel", "취소", "Cancel"),
    ("project.close", "닫기", "Close"),
    ("project.new.title", "새 프로젝트", "New Project"),
    ("project.new.name", "이름", "Name"),
    ("project.new.name_hint", "프로젝트 이름", "Project name"),
    ("project.new.location", "위치", "Location"),
    ("project.new.browse", "찾아보기…", "Browse…"),
    (
        "project.new.browse_title",
        "프로젝트를 만들 폴더",
        "Folder to make the project in",
    ),
    ("project.new.create", "만들기", "Create"),
    ("project.new.open", "열기", "Open"),
    (
        "project.new.is_project",
        "이미 프로젝트입니다: {}",
        "This folder already is a project: {}",
    ),
    (
        "project.new.empty_name",
        "이름을 입력하세요",
        "Enter a name",
    ),
    (
        "project.new.bad_location",
        "위치는 절대 경로여야 합니다",
        "The location must be an absolute path",
    ),
    (
        "project.new.unusable_name",
        "이 이름으로는 폴더를 만들 수 없습니다",
        "This name cannot be used for a folder",
    ),
    (
        "project.new.checking",
        "폴더를 확인하는 중…",
        "Checking the folder…",
    ),
    (
        "project.new.not_folder",
        "그 위치에 폴더가 아닌 파일이 있습니다",
        "There is a file, not a folder, at that location",
    ),
    (
        "project.new.existing",
        "이미 있는 폴더를 프로젝트로 삼습니다",
        "The existing folder becomes the project",
    ),
    (
        "project.new.has_pdfs",
        "이 폴더의 문서 {n}개가 프로젝트의 문서가 됩니다",
        "The {n} documents in this folder become the project's documents",
    ),
    ("project.open_title", "프로젝트 열기", "Open Project"),
    (
        "project.missing",
        "폴더가 없습니다: {}",
        "The folder does not exist: {}",
    ),
    ("project.import_title", "가져올 문서", "Documents to Import"),
    (
        "project.import_folder_title",
        "가져올 문서가 있는 폴더",
        "Folder to Import Documents From",
    ),
    ("project.prompt.title", "프로젝트 열기", "Open Project"),
    (
        "project.prompt.text",
        "프로젝트가 아닙니다. 프로젝트로 만들까요?\n{}",
        "This folder is not a project. Make it one?\n{}",
    ),
    ("project.prompt.make", "만들기", "Make Project"),
    (
        "project.prompt.folder",
        "그냥 폴더로 열기",
        "Open as Folder",
    ),
    ("project.prompt.default_name", "프로젝트", "Project"),
    ("project.conflict.title", "이름이 같은 파일", "Same Name"),
    (
        "project.conflict.text",
        "이름이 같은 다른 파일이 있습니다: {}",
        "There is another file with the same name: {}",
    ),
    (
        "project.conflict.existing",
        "프로젝트에 있는 것",
        "In the project",
    ),
    ("project.conflict.incoming", "가져오는 것", "Being imported"),
    (
        "project.conflict.all",
        "남은 충돌에도 적용",
        "Apply to the remaining clashes",
    ),
    ("project.conflict.replace", "교체", "Replace"),
    ("project.conflict.keep_both", "둘 다 보관", "Keep Both"),
    ("project.conflict.skip", "건너뛰기", "Skip"),
    (
        "project.pick.title",
        "폴더에서 가져오기 — {}",
        "Import from Folder — {}",
    ),
    (
        "project.pick.scanning",
        "문서를 찾는 중…",
        "Looking for documents…",
    ),
    ("project.pick.filter", "경로로 거르기", "Filter by path"),
    ("project.pick.all", "모두 선택", "Select All"),
    ("project.pick.none", "모두 해제", "Select None"),
    (
        "project.pick.totals",
        "{n}개 선택 · {size}",
        "{n} selected · {size}",
    ),
    (
        "project.pick.keep",
        "하위 폴더 구조 유지",
        "Keep sub-folders",
    ),
    ("project.pick.into", "대상 폴더: {}", "Into: {}"),
    ("project.pick.import", "가져오기 ({n}개)", "Import ({n})"),
    (
        "project.pick.row",
        "가져오기: {path}, {size}, {check}",
        "Import: {path}, {size}, {check}",
    ),
    ("project.pick.checked", "선택됨", "checked"),
    ("project.pick.unchecked", "선택 안 됨", "unchecked"),
    ("project.pick.already", "이미 있음", "already there"),
    ("project.import.starting", "가져오는 중…", "Importing…"),
    (
        "project.import.progress",
        "가져오는 중 {i} / {n} — {name}",
        "Importing {i} / {n} — {name}",
    ),
    ("project.import.queued", " (대기 {n})", " ({n} waiting)"),
    ("project.import.done", "{n}개 가져옴", "{n} imported"),
    (
        "project.import.already",
        "{n}개는 이미 있음",
        "{n} already there",
    ),
    ("project.import.skipped", "{n}개 건너뜀", "{n} skipped"),
    ("project.import.failed", "{n}개 실패", "{n} failed"),
    ("project.import.cancelled", "취소됨 — {}", "Cancelled — {}"),
    ("project.import.cancel", "가져오기 취소", "Cancel Import"),
    ("project.import.details", "자세히", "Details"),
    ("project.details.title", "가져오기 결과", "Import Result"),
    (
        "project.detail.already",
        "이미 있음: {}",
        "already there: {}",
    ),
    (
        "project.detail.not_pdf",
        "PDF·Markdown 문서가 아님",
        "not a PDF or Markdown document",
    ),
    ("project.detail.hidden", "숨김 파일", "hidden file"),
    (
        "project.detail.inside",
        "이미 프로젝트 안에 있음",
        "already inside the project",
    ),
    (
        "project.detail.declined",
        "이름이 같아 건너뜀",
        "skipped: same name",
    ),
    ("project.detail.failed", "실패: {}", "failed: {}"),
    (
        "project.detail.not_pdf_count",
        "문서(PDF·Markdown)가 아닌 파일 {n}개는 건너뜀",
        "{n} files that are not documents (PDF, Markdown) were left out",
    ),
    (
        "project.detail.images_outside",
        "Markdown 문서 폴더 밖에 있는 그림 {n}개는 복사하지 않음",
        "{n} images outside the folder of their Markdown document were not copied",
    ),
    ("project.name.empty", "이름을 입력하세요", "Enter a name"),
    (
        "project.name.invalid",
        "쓸 수 없는 이름입니다(/ 나 . 으로 시작하는 이름)",
        "This name cannot be used (/ or a leading .)",
    ),
    (
        "project.name.bad_char",
        "이름에 쓸 수 없는 글자가 있습니다: {} (\\ / : * ? \" < > | 는 쓸 수 없습니다)",
        "The name has a character that cannot be used: {} (not \\ / : * ? \" < > |)",
    ),
    (
        "project.name.trailing",
        "이름은 점(.)이나 공백으로 끝날 수 없습니다",
        "A name cannot end with a dot or a space",
    ),
    (
        "project.name.reserved",
        "Windows 가 장치 이름으로 쓰는 이름이라 쓸 수 없습니다: {} (CON, PRN, AUX, NUL, COM1, LPT1 …)",
        "Windows keeps this name for a device: {} (CON, PRN, AUX, NUL, COM1, LPT1 …)",
    ),
    (
        "project.name.too_long",
        "이름이 너무 깁니다(255자까지)",
        "The name is too long (255 characters at most)",
    ),
    (
        "project.error.already",
        "이미 프로젝트입니다: {}",
        "Already a project: {}",
    ),
    (
        "project.error.exists",
        "이미 있습니다: {}",
        "Already exists: {}",
    ),
    (
        "project.error.missing",
        "없습니다: {}",
        "Does not exist: {}",
    ),
    (
        "project.error.path",
        "프로젝트 밖이거나 바꿀 수 없는 경로입니다: {}",
        "Not a path that can be changed in the project: {}",
    ),
    (
        "project.error.io",
        "파일을 다루지 못했습니다: {}",
        "File operation failed: {}",
    ),
    ("project.restored", "되살렸습니다: {}", "Restored: {}"),
    (
        "project.trashed",
        "프로젝트의 휴지통으로 옮겼습니다: {}",
        "Moved to the project's trash: {}",
    ),
    (
        "project.trash.confirm_title",
        "프로젝트에서 지우기",
        "Remove from Project",
    ),
    (
        "project.trash.confirm",
        "{}\n프로젝트의 휴지통으로 옮깁니다. 원본 파일은 건드리지 않습니다.",
        "{}\nThis moves it to the project's trash. The original file is not touched.",
    ),
    ("project.trash.move", "휴지통으로 옮기기", "Move to Trash"),
    ("project.trash.title", "프로젝트 휴지통", "Project Trash"),
    (
        "project.trash.empty",
        "휴지통이 비어 있습니다",
        "The trash is empty",
    ),
    ("project.trash.restore", "되살리기", "Restore"),
    ("project.trash.empty_button", "휴지통 비우기", "Empty Trash"),
    ("start.recent_projects", "최근 프로젝트", "Recent projects"),
    ("start.new_project_button", "새 프로젝트", "New project"),
    (
        "window.title_project",
        "{title} — {project} — refdesk",
        "{title} — {project} — refdesk",
    ),
    ("tab.start", "시작", "Start"),
    ("tab.unknown", "(알 수 없음)", "(unknown)"),
    ("start.open_button", "파일 열기", "Open a file"),
    ("start.open_folder_button", "폴더 열기", "Open a folder"),
    ("start.recent", "최근 문서", "Recent documents"),
    ("start.recent_folders", "최근 폴더", "Recent folders"),
    (
        "start.no_recent",
        "최근에 연 문서가 없습니다",
        "No recently opened documents",
    ),
    ("start.missing", "파일 없음", "File not found"),
    ("start.shortcuts", "단축키", "Shortcuts"),
    ("time.just_now", "방금", "just now"),
    ("time.minutes", "{n}분 전", "{n} min ago"),
    ("time.hours", "{n}시간 전", "{n} h ago"),
    ("time.days", "{n}일 전", "{n} days ago"),
    ("time.months", "{n}개월 전", "{n} months ago"),
    ("time.years", "{n}년 전", "{n} years ago"),
    (
        "start.hint",
        "PDF 나 Markdown 파일을 열어 읽기 시작하세요.",
        "Open a PDF or Markdown file to start reading.",
    ),
    ("doc.path", "경로", "Path"),
    ("doc.loading", "여는 중…", "Opening…"),
    ("doc.pages", "{} 쪽", "{} pages"),
    (
        "doc.needs_password",
        "암호가 필요합니다",
        "A password is required",
    ),
    ("doc.failed", "열 수 없습니다: {}", "Could not open: {}"),
    ("doc.retry", "다시 시도", "Try Again"),
    ("dialog.title", "문서 열기", "Open documents"),
    (
        "dialog.filter",
        "PDF·Markdown 문서",
        "PDF and Markdown documents",
    ),
    (
        "link.not_opened",
        "{name} 은(는) 없거나 실행할 수 있는 파일이라 열지 않았습니다",
        "{name} was not opened: it is missing or a file that can run",
    ),
    (
        "link.remote_not_opened",
        "{name} 은(는) 다른 컴퓨터에 있는 파일이라 열지 않았습니다",
        "{name} was not opened: it is on another computer",
    ),
    (
        "link.open_confirm_title",
        "다른 프로그램으로 열까요?",
        "Open with another program?",
    ),
    (
        "link.open_confirm_body",
        "링크가 가리키는 이 파일은 문서가 아니어서, 이 형식의 기본 프로그램으로 엽니다. 믿을 수 있는 파일일 때만 여세요.",
        "The link points to this file, which is not a document; it opens with the default program for its type. Open it only if you trust it.",
    ),
    ("link.open_confirm_open", "열기", "Open"),
    ("link.open_confirm_cancel", "취소", "Cancel"),
    ("dialog.folder_title", "폴더 열기", "Open a folder"),
    (
        "menu.markdown_line_length",
        "Markdown 한 줄 길이",
        "Markdown Line Length",
    ),
    ("md.line.narrow", "좁게", "Narrow"),
    ("md.line.normal", "보통", "Normal"),
    ("md.line.wide", "넓게", "Wide"),
    (
        "md.line.note",
        "바꾸면 열린 Markdown 문서를 다시 배치합니다. 하이라이트·책갈피·마크의 위치가 어긋날 수 있습니다.",
        "Changing it lays open Markdown documents out again. Highlights, bookmarks and marks may end up in the wrong place.",
    ),
    (
        "status.markdown_line_length",
        "Markdown 한 줄 길이: {}",
        "Markdown line length: {}",
    ),
    (
        "cli.help",
        "사용법:
  refdesk [옵션] [폴더] [파일[#page=N]]...
  refdesk --find 글 [폴더] [파일...]
  refdesk --diff 이전.pdf 이후.pdf
  refdesk --translate 글
  refdesk --install-model

옵션:
  --find 글              연 뒤 열린 모든 문서에서 그 글을 찾는다
  --diff A B             두 문서를 비교한다
  --translate 글         설정된 모델로 번역해 출력하고 끝낸다 (창을 띄우지 않는다)
  --install-model        번역 모델 받기 화면을 연다 (실행 중이면 그 창에서).
                         --no-single-instance 만 함께 쓸 수 있다
  --no-single-instance   실행 중인 인스턴스를 찾지 않고 새로 띄운다 (개발용)
  --no-restore           마지막 세션을 복원하지 않는다
  -h, --help             이 도움말을 보인다
  -V, --version          버전을 보인다
  --                     이 뒤의 인자는 모두 파일로 본다

폴더를 주면 그 폴더를 작업 폴더로 열어 왼쪽 탐색기에 보인다.
이미 실행 중이면 새 창을 띄우지 않고 그 창에 탭으로 연다.",
        "Usage:
  refdesk [options] [folder] [file[#page=N]]...
  refdesk --find text [folder] [file...]
  refdesk --diff old.pdf new.pdf
  refdesk --translate text
  refdesk --install-model

Options:
  --find text            search all open documents for the text once they are open
  --diff A B             compare two documents
  --translate text       translate the text with the configured model, print it and exit (no window)
  --install-model        open the dialog that downloads the translation model (in the running
                         refdesk if there is one); takes only --no-single-instance with it
  --no-single-instance   start a new instance without looking for a running one (for development)
  --no-restore           do not restore the last session
  -h, --help             show this help
  -V, --version          show the version
  --                     treat everything after it as a file

A folder opens as the workspace and is shown in the explorer on the left.
If refdesk is already running, the files open as tabs in its window instead of a new one.",
    ),
    (
        "cli.unknown_option",
        "알 수 없는 옵션: {}",
        "unknown option: {}",
    ),
    (
        "cli.diff_needs_two",
        "--diff 에는 파일 두 개가 필요합니다",
        "--diff needs two files",
    ),
    (
        "cli.diff_twice",
        "--diff 는 한 번만 쓸 수 있습니다",
        "--diff can be used only once",
    ),
    (
        "cli.diff_with_files",
        "--diff 는 다른 파일과 함께 쓸 수 없습니다",
        "--diff cannot be combined with other files",
    ),
    (
        "cli.find_needs_text",
        "--find 에는 찾을 글이 필요합니다",
        "--find needs the text to find",
    ),
    (
        "cli.find_twice",
        "--find 는 한 번만 쓸 수 있습니다",
        "--find can be used only once",
    ),
    (
        "cli.translate_needs_text",
        "--translate 에는 번역할 글이 필요합니다",
        "--translate needs the text to translate",
    ),
    (
        "cli.translate_alone",
        "--translate 는 다른 인자와 함께 쓸 수 없습니다",
        "--translate cannot be combined with other arguments",
    ),
    (
        "cli.install_model_alone",
        "--install-model 은 --no-single-instance 말고 다른 인자와 함께 쓸 수 없습니다",
        "--install-model cannot be combined with other arguments than --no-single-instance",
    ),
    (
        "cli.find_with_diff",
        "--find 는 --diff 와 함께 쓸 수 없습니다",
        "--find cannot be combined with --diff",
    ),
    (
        "diff.tab_title",
        "비교: {left} ↔ {right}",
        "Compare: {left} ↔ {right}",
    ),
    (
        "diff.counts",
        "추가 {added} · 삭제 {removed} · 변경 {modified}",
        "{added} added · {removed} removed · {modified} changed",
    ),
    ("diff.sync", "동기 스크롤", "Sync Scrolling"),
    ("diff.options", "옵션", "Options"),
    (
        "diff.opt_skip_repeated",
        "반복되는 머리글·바닥글 무시",
        "Ignore repeated headers and footers",
    ),
    ("diff.opt_ignore_case", "대소문자 무시", "Ignore case"),
    ("diff.swap", "좌우 바꾸기", "Swap Sides"),
    ("diff.running", "비교하는 중…", "Comparing…"),
    ("diff.cancel", "취소", "Cancel"),
    (
        "diff.cancelled",
        "비교를 취소했습니다",
        "The comparison was cancelled",
    ),
    ("diff.rerun", "다시 비교", "Compare Again"),
    (
        "diff.failed",
        "비교할 수 없습니다: {}",
        "Could not compare: {}",
    ),
    (
        "diff.no_document",
        "문서가 열려 있지 않습니다",
        "The document is not open",
    ),
    ("diff.no_changes", "차이가 없습니다", "No differences"),
    (
        "diff.approximate",
        "일부 구간은 대략적으로 비교했습니다",
        "Some parts were compared only roughly",
    ),
    (
        "diff.stale",
        "문서가 바뀌었습니다 — 다시 비교하세요",
        "A document has changed — compare again",
    ),
    (
        "diff.first_change",
        "첫 변경입니다",
        "This is the first change",
    ),
    (
        "diff.last_change",
        "마지막 변경입니다",
        "This is the last change",
    ),
    (
        "cmd.diff.toggle_margin_guides",
        "비교: 제외 여백 표시 켜기/끄기",
        "Compare: Toggle Excluded Margin Lines",
    ),
    ("diff.margins", "제외 여백", "Excluded Margins"),
    (
        "diff.margins_hint",
        "쪽 가장자리의 비율. 이 띠 안의 낱말은 비교하지 않습니다.",
        "Share of the page edge. Words inside these bands are not compared.",
    ),
    ("diff.margin_top", "위", "Top"),
    ("diff.margin_bottom", "아래", "Bottom"),
    ("diff.margin_left", "왼쪽", "Left"),
    ("diff.margin_right", "오른쪽", "Right"),
    ("diff.margin_reset", "모두 0 으로", "Reset All to 0"),
    (
        "diff.margin_summary",
        "여백 제외: {}",
        "Margins excluded: {}",
    ),
    ("changes.title", "변경 목록", "Changes"),
    ("changes.kind_added", "추가", "Added"),
    ("changes.kind_removed", "삭제", "Removed"),
    ("changes.kind_modified", "변경", "Changed"),
    (
        "changes.filter_hint",
        "이 종류를 목록에서 보이거나 숨깁니다",
        "Show or hide this kind in the list",
    ),
    ("changes.start", "문서 처음", "Start of document"),
    ("changes.page", "{n}쪽", "p. {n}"),
    (
        "changes.page_both",
        "이전 {left}쪽 → 이후 {right}쪽",
        "old p. {left} → new p. {right}",
    ),
    ("changes.tip_left", "이전", "Old"),
    ("changes.tip_right", "이후", "New"),
    (
        "changes.all_hidden",
        "표시할 종류가 모두 꺼져 있습니다",
        "Every kind is switched off",
    ),
    (
        "changes.no_result",
        "비교 결과가 없습니다",
        "There is no comparison result",
    ),
    ("diff.compare_with", "다른 문서와 비교", "Compare With"),
    (
        "diff.no_other_docs",
        "열린 다른 문서가 없습니다",
        "No other open documents",
    ),
    ("diff.dialog_title", "문서 비교", "Compare Documents"),
    ("diff.dialog_left", "이전(왼쪽)", "Older (left)"),
    ("diff.dialog_right", "이후(오른쪽)", "Newer (right)"),
    ("diff.dialog_pick", "문서를 고르세요", "Choose a document"),
    ("diff.dialog_from_file", "파일에서…", "From File…"),
    ("diff.dialog_compare", "비교", "Compare"),
    ("diff.dialog_close", "닫기", "Close"),
    (
        "diff.dialog_file_title",
        "비교할 문서 고르기",
        "Choose a document to compare",
    ),
    ("cmd.view.goto_page", "쪽으로 이동…", "Go to Page…"),
    ("cmd.nav.back", "뒤로", "Back"),
    ("cmd.nav.forward", "앞으로", "Forward"),
    ("link.page", "{page}쪽", "Page {page}"),
    (
        "link.page_title",
        "{page}쪽 — {title}",
        "Page {page} — {title}",
    ),
    (
        "link.file_page",
        "{name} — {page}쪽",
        "{name} — page {page}",
    ),
    ("cmd.view.zoom_region", "영역 확대", "Zoom to Area"),
    ("cmd.view.zoom_back", "이전 배율로", "Previous Zoom"),
    (
        "zoom_region.hint",
        "확대할 영역을 끌어 잡으세요 — Esc 로 취소",
        "Drag over the area to zoom to — Esc to cancel",
    ),
    ("cmd.nav.link_hints", "링크 힌트", "Link Hints"),
    (
        "cmd.nav.link_hints_new_tab",
        "링크 힌트: 새 탭에서",
        "Link Hints: Open in New Tab",
    ),
    ("hints.none", "보이는 링크가 없습니다", "No links in view"),
    (
        "hints.a11y",
        "링크 힌트 {label}: {target}",
        "Link hint {label}: {target}",
    ),
    ("pin.button", "미리보기 고정", "Pin preview"),
    (
        "pin.window",
        "고정한 미리보기: {title}",
        "Pinned preview: {title}",
    ),
    ("pin.go", "여기로 가기", "Go there"),
    ("pin.close", "고정한 미리보기 닫기", "Close pinned preview"),
    ("pin.resize", "크기 바꾸기", "Resize"),
    (
        "cmd.view.close_pinned",
        "고정한 미리보기 모두 닫기",
        "Close All Pinned Previews",
    ),
    ("cmd.palette.commands", "명령 팔레트…", "Command Palette…"),
    ("cmd.palette.quick_open", "빠른 열기…", "Quick Open…"),
    (
        "palette.hint_commands",
        "명령 이름을 입력하세요",
        "Type a command",
    ),
    (
        "palette.hint_quick_open",
        "열린 탭이나 최근 문서의 이름을 입력하세요",
        "Type the name of an open tab or a recent document",
    ),
    ("palette.no_match", "일치하는 항목이 없습니다", "No matches"),
    ("palette.recent", "최근 문서", "Recent"),
    ("palette.folder", "작업 폴더", "Folder"),
    (
        "palette.folder_more",
        "작업 폴더의 파일 {n}개 더 — 이름을 입력하면 나옵니다",
        "{n} more files in the folder — type to find them",
    ),
    ("palette.window_n", "창 {n}", "Window {n}"),
    (
        "status.page",
        "{page} / {count} 쪽",
        "Page {page} of {count}",
    ),
    ("status.goto", "이동할 쪽:", "Go to page:"),
    (
        "status.preloading",
        "미리 불러오는 중 {done} / {total}",
        "Preloading {done} / {total}",
    ),
    ("status.zoom_choose", "배율 고르기", "Choose the zoom"),
    (
        "status.zoom_hint",
        "Ctrl+휠로도 확대·축소할 수 있습니다",
        "Ctrl+wheel zooms too",
    ),
    ("doc.password_submit", "열기", "Open"),
    (
        "doc.password_wrong",
        "암호가 맞지 않습니다",
        "The password is not correct",
    ),
];

/// Picks the language from a locale name: `LANG` on Linux (`ko_KR.UTF-8`), a BCP 47 name on
/// Windows (`ko-KR`). Korean when the language part (before `_`, `-`, `.` or `@`) is `ko`.
pub fn lang_from_env_value(value: Option<&str>) -> Lang {
    let language = value.and_then(|v| v.split(['_', '-', '.', '@']).next());
    match language {
        Some(l) if l.eq_ignore_ascii_case("ko") => Lang::Ko,
        _ => Lang::En,
    }
}

/// The language of this process, decided once: [`force_lang`] or else `LANG`.
static LANG: OnceLock<Lang> = OnceLock::new();

/// Sets the language for the rest of the process (the `language` setting). Has no effect once
/// any text was looked up; returns whether it took effect.
pub fn force_lang(lang: Lang) -> bool {
    LANG.set(lang).is_ok()
}

/// The language of this process, decided once from [`force_lang`] or the system's interface
/// language ([`refdesk_core::platform::ui_language`]: `LANG` on Linux, the display language on
/// Windows).
///
/// Tests do not follow the system: they run in English unless they force a language, so that
/// they pass on a Korean Windows or Linux too (headless egui has no Korean font).
pub fn current_lang() -> Lang {
    *LANG.get_or_init(|| {
        if cfg!(test) {
            Lang::En
        } else {
            lang_from_env_value(refdesk_core::platform::ui_language().as_deref())
        }
    })
}

/// Looks `key` up for `lang`. `None` when the key is not in the table.
pub fn lookup(lang: Lang, key: &str) -> Option<&'static str> {
    TABLE
        .iter()
        .find(|(k, _, _)| *k == key)
        .map(|(_, ko, en)| match lang {
            Lang::Ko => *ko,
            Lang::En => *en,
        })
}

/// The text for `key` in the current language. An unknown key shows as `"???"` and is logged.
pub fn tr(key: &str) -> &'static str {
    match lookup(current_lang(), key) {
        Some(text) => text,
        None => {
            log::warn!("missing translation key: {key}");
            "???"
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lang_follows_the_lang_variable() {
        assert_eq!(lang_from_env_value(Some("ko_KR.UTF-8")), Lang::Ko);
        assert_eq!(lang_from_env_value(Some("ko")), Lang::Ko);
        assert_eq!(lang_from_env_value(Some("en_US.UTF-8")), Lang::En);
        assert_eq!(lang_from_env_value(Some("C")), Lang::En);
        assert_eq!(lang_from_env_value(None), Lang::En);
        // Windows display languages.
        assert_eq!(lang_from_env_value(Some("ko-KR")), Lang::Ko);
        assert_eq!(lang_from_env_value(Some("en-US")), Lang::En);
        assert_eq!(lang_from_env_value(Some("ja-JP")), Lang::En);
        // Konkani is not Korean.
        assert_eq!(lang_from_env_value(Some("kok-IN")), Lang::En);
        assert_eq!(lang_from_env_value(Some("kok_IN.UTF-8")), Lang::En);
        assert_eq!(lang_from_env_value(Some("ko_KR@euro")), Lang::Ko);
    }

    #[test]
    fn table_has_unique_keys_and_no_empty_text() {
        for (i, (key, ko, en)) in TABLE.iter().enumerate() {
            assert!(!ko.is_empty() && !en.is_empty(), "empty text for {key}");
            assert!(
                TABLE[..i].iter().all(|(k, _, _)| k != key),
                "duplicate key {key}"
            );
        }
    }

    #[test]
    fn lookup_returns_the_requested_language() {
        assert_eq!(lookup(Lang::Ko, "tab.start"), Some("시작"));
        assert_eq!(lookup(Lang::En, "tab.start"), Some("Start"));
        assert_eq!(lookup(Lang::En, "no.such.key"), None);
    }
}
