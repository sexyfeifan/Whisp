import type { UiLanguage } from "../../lib/constants";

const historyLabels = {
  "zh-CN": {
    record: "录音", more: "更多操作", tags: "标签", allTags: "全部标签", addTag: "添加标签",
    resetFilters: "清除筛选", loadError: "无法加载历史记录。", play: "播放录音", pause: "暂停", select: "选择记录",
  },
  en: {
    record: "Record", more: "More actions", tags: "Tags", allTags: "All tags", addTag: "Add tag",
    resetFilters: "Clear filters", loadError: "Could not load the history.", play: "Play recording", pause: "Pause", select: "Select entry",
  },
  ja: {
    record: "録音", more: "その他の操作", tags: "タグ", allTags: "すべてのタグ", addTag: "タグを追加",
    resetFilters: "絞り込みを解除", loadError: "履歴を読み込めませんでした。", play: "録音を再生", pause: "一時停止", select: "履歴を選択",
  },
  ko: {
    record: "녹음", more: "더 보기", tags: "태그", allTags: "모든 태그", addTag: "태그 추가",
    resetFilters: "필터 지우기", loadError: "기록을 불러올 수 없습니다.", play: "녹음 재생", pause: "일시 정지", select: "기록 선택",
  },
};

export function getHistoryLabels(language: UiLanguage) {
  return historyLabels[language] ?? historyLabels.en;
}
