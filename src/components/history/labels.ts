import type { UiLanguage } from "../../lib/constants";

const historyLabels = {
  "zh-CN": {
    heading: "转写记录", search: "搜索转写内容", more: "更多操作", tags: "标签", allTags: "全部标签", addTag: "添加标签",
    resetFilters: "清除筛选", loadError: "无法加载历史记录。", play: "播放录音", pause: "暂停", select: "选择记录",
    listen: "回听", polished: "润色稿", back: "返回记录", details: "转写详情",
    audio: "音频", estimatedCost: "估算费用", polishTokens: "润色 Token",
    selectMultiple: "选择多条记录", finishSelection: "结束多选", untitled: "无标题转写",
  },
  en: {
    heading: "Transcriptions", search: "Search transcriptions", more: "More actions", tags: "Tags", allTags: "All tags", addTag: "Add tag",
    resetFilters: "Clear filters", loadError: "Could not load the history.", play: "Play recording", pause: "Pause", select: "Select entry",
    listen: "Listen", polished: "Polished", back: "Back to transcriptions", details: "Transcription details",
    audio: "Audio", estimatedCost: "Estimated cost", polishTokens: "Polish tokens",
    selectMultiple: "Select multiple entries", finishSelection: "Finish selecting", untitled: "Untitled transcription",
  },
  ja: {
    heading: "文字起こし履歴", search: "文字起こしを検索", more: "その他の操作", tags: "タグ", allTags: "すべてのタグ", addTag: "タグを追加",
    resetFilters: "絞り込みを解除", loadError: "履歴を読み込めませんでした。", play: "録音を再生", pause: "一時停止", select: "履歴を選択",
    listen: "聞き直す", polished: "整形済み", back: "履歴に戻る", details: "文字起こしの詳細",
    audio: "音声", estimatedCost: "推定費用", polishTokens: "整形トークン",
    selectMultiple: "複数の履歴を選択", finishSelection: "選択を終了", untitled: "無題の文字起こし",
  },
  ko: {
    heading: "전사 기록", search: "전사 내용 검색", more: "더 보기", tags: "태그", allTags: "모든 태그", addTag: "태그 추가",
    resetFilters: "필터 지우기", loadError: "기록을 불러올 수 없습니다.", play: "녹음 재생", pause: "일시 정지", select: "기록 선택",
    listen: "다시 듣기", polished: "다듬은 글", back: "기록으로 돌아가기", details: "전사 상세 정보",
    audio: "오디오", estimatedCost: "예상 비용", polishTokens: "다듬기 토큰",
    selectMultiple: "여러 기록 선택", finishSelection: "선택 종료", untitled: "제목 없는 전사",
  },
};

export function getHistoryLabels(language: UiLanguage) {
  return historyLabels[language] ?? historyLabels.en;
}
