import { useRef, useState } from "react";
import {
  Copy, Trash2, RefreshCw, Loader2, Download, FileText,
  Sparkles, X, Tag, Play, BookPlus,
} from "lucide-react";
import { Card } from "../ui/card";
import { Badge } from "../ui/badge";
import { IconButton } from "../IconButton";
import { AudioPlayer } from "../AudioPlayer";
import { formatTime, formatDuration, displaySpeechLanguage, cn } from "../../lib/utils";
import type { UiLanguage } from "../../lib/constants";
import type { HistoryEntry } from "../../types";
import { HistoryActions } from "./HistoryActions";
import { getHistoryLabels } from "./labels";

interface HistoryEntryCardProps {
  entry: HistoryEntry;
  selectedIds: Set<number>;
  setSelectedIds: React.Dispatch<React.SetStateAction<Set<number>>>;
  expandedId: number | null;
  setExpandedId: React.Dispatch<React.SetStateAction<number | null>>;
  copied: number | null;
  showPolished: Record<number, boolean>;
  setShowPolished: React.Dispatch<React.SetStateAction<Record<number, boolean>>>;
  entryTags: Record<number, string[]>;
  addingTagToEntry: number | null;
  setAddingTagToEntry: (id: number | null) => void;
  tagInputValue: string;
  setTagInputValue: (val: string) => void;
  handleAddTag: (entryId: number, tag: string) => Promise<void>;
  handleRemoveTag: (entryId: number, tag: string) => Promise<void>;
  handleExport: (entryId: number, fmt: string) => Promise<void>;
  handleSummary: (entryId: number, text: string) => Promise<void>;
  retrying: number | null;
  retryEntry: (id: number) => Promise<void>;
  deleteEntry: (id: number) => Promise<void>;
  copyText: (text: string, id: number) => Promise<void>;
  openAudioId: number | null;
  onOpenAudio: (id: number | null) => void;
  audioPlayingEntryId: number | null;
  audioCurrentTime: number;
  audioTotalDuration: number;
  setAudioPlayingEntryId: (id: number | null) => void;
  setAudioCurrentTime: (t: number) => void;
  setAudioTotalDuration: (d: number) => void;
  m: Record<string, string>;
  uiLanguage: UiLanguage;
  onAddVocabulary: (selectedText: string) => void;
}

export function HistoryEntryCard({
  entry, selectedIds, setSelectedIds, expandedId, setExpandedId,
  copied, showPolished, setShowPolished,
  entryTags, addingTagToEntry, setAddingTagToEntry,
  tagInputValue, setTagInputValue, handleAddTag, handleRemoveTag,
  handleExport,
  handleSummary, retrying, retryEntry, deleteEntry, copyText,
  openAudioId, onOpenAudio,
  audioPlayingEntryId, audioCurrentTime, audioTotalDuration,
  setAudioPlayingEntryId, setAudioCurrentTime, setAudioTotalDuration,
  m, uiLanguage, onAddVocabulary,
}: HistoryEntryCardProps) {
  const failed = entry.status === "failed";
  const canRetry = Boolean(entry.audio_path);
  const labels = getHistoryLabels(uiLanguage);
  const [showExports, setShowExports] = useState(false);
  const textRef = useRef<HTMLDivElement>(null);
  const showEdited = showPolished[entry.id] !== false && Boolean(entry.polished_text);
  const activeText = (showEdited ? entry.polished_text : entry.text) ?? entry.text;
  const audioOpen = openAudioId === entry.id;
  const tags = entryTags[entry.id] ?? [];

  return (
      <Card
        className="relative p-4 border-[hsl(var(--hairline))] hover:translate-y-0 focus-within:z-20 focus-within:border-[hsl(var(--hairline-strong))]"
        style={{
          borderColor: failed ? "hsl(var(--destructive) / 0.3)" : undefined,
        }}
      >
        <div className="flex items-start justify-between gap-3">
          <div className="flex items-start gap-2">
            <input
              type="checkbox"
              aria-label={labels.select}
              checked={selectedIds.has(entry.id)}
              onChange={(e) => {
                setSelectedIds((prev) => {
                  const next = new Set(prev);
                  if (e.target.checked) next.add(entry.id); else next.delete(entry.id);
                  return next;
                });
              }}
              className="mt-0.5 shrink-0"
            />
            <div className="flex items-center gap-x-2 gap-y-1 flex-wrap text-xs text-[hsl(var(--steel))]">
              {failed && <Badge variant="danger">{m.statusFailed}</Badge>}
              <span>{formatTime(entry.timestamp, uiLanguage)}</span>
              {entry.duration_ms ? <span>{formatDuration(entry.duration_ms)}</span> : null}
            </div>
          </div>
          <div className="flex items-center gap-0.5 -mr-1 -mt-1 shrink-0">
            {entry.audio_path && (
              <IconButton title={audioOpen ? m.close : labels.play} onClick={() => onOpenAudio(audioOpen ? null : entry.id)}>
                {audioOpen ? <X size={15} /> : <Play size={15} />}
              </IconButton>
            )}
            <IconButton title={failed ? m.copyError : m.copy}
              onClick={() => void copyText(failed ? entry.error_message ?? entry.text : activeText, entry.id)}
              accent={copied === entry.id}>
              <Copy size={15} />
            </IconButton>
            <HistoryActions label={labels.more}>
              {(close) => (
                <>
                  {!failed && (
                    <>
                      <button type="button" className="history-action" onClick={() => { close(); void handleSummary(entry.id, activeText); }}>
                        <Sparkles size={14} /> {m.aiSummary}
                      </button>
                      <button type="button" className="history-action" aria-expanded={showExports} onClick={() => setShowExports(!showExports)}>
                        <Download size={14} /> {m.exportFormat}
                      </button>
                      {showExports && (
                        <div className="history-action-group">
                          {(["srt", "markdown", "csv", "json", "txt"] as const).map((fmt) => (
                            <button key={fmt} type="button" className="history-action" onClick={() => { setShowExports(false); close(); void handleExport(entry.id, fmt); }}>
                              <FileText size={14} /> {fmt === "markdown" ? "Markdown" : fmt.toUpperCase()}
                            </button>
                          ))}
                        </div>
                      )}
                    </>
                  )}
                  <button type="button" className="history-action" onClick={() => { close(); setAddingTagToEntry(entry.id); setTagInputValue(""); }}>
                    <Tag size={14} /> {labels.addTag}
                  </button>
                  {canRetry && (
                    <button type="button" className="history-action" disabled={retrying === entry.id} onClick={() => { close(); void retryEntry(entry.id); }}>
                      {retrying === entry.id ? <Loader2 size={14} className="animate-spin" /> : <RefreshCw size={14} />} {m.retry}
                    </button>
                  )}
                  {!failed && (
                    <button type="button" className="history-action" onPointerDown={(event) => event.preventDefault()} onClick={() => {
                      const selection = window.getSelection();
                      const selectedText = selection && textRef.current?.contains(selection.anchorNode) && textRef.current.contains(selection.focusNode)
                        ? selection.toString().trim()
                        : "";
                      close();
                      onAddVocabulary(selectedText);
                    }}>
                      <BookPlus size={14} /> {m.addToVocabulary}
                    </button>
                  )}
                  <button type="button" className="history-action history-action-danger" onClick={() => { close(); void deleteEntry(entry.id); }}>
                    <Trash2 size={14} /> {m.delete}
                  </button>
                </>
              )}
            </HistoryActions>
          </div>
        </div>

        <div ref={textRef} className="mt-2">
          {failed ? (
            <div className="rounded-md border border-[hsl(var(--destructive)/0.3)] bg-[hsl(var(--destructive)/0.06)] p-2">
              <div
                className="text-sm cursor-text break-words"
                style={{ color: "hsl(var(--destructive))", userSelect: "text", WebkitUserSelect: "text" }}
              >{entry.error_message ?? entry.text}</div>
            </div>
          ) : (
            <>
              {entry.polished_text && entry.polished_text.length > 0 && (
                <div style={{ display: 'flex', gap: '4px', marginBottom: '4px' }}>
                  <button
                    type="button"
                    aria-pressed={showEdited}
                    onClick={(e) => { e.stopPropagation(); setShowPolished(prev => ({...prev, [entry.id]: true})); }}
                    className={cn('text-xs px-2 py-0.5 rounded transition-colors',
                      showEdited ? 'bg-[hsl(var(--accent))] text-[hsl(var(--accent-foreground))]' : 'text-[hsl(var(--steel))] hover:bg-[hsl(var(--surface))]')}
                  >{m.aiPolish}</button>
                  <button
                    type="button"
                    aria-pressed={!showEdited}
                    onClick={(e) => { e.stopPropagation(); setShowPolished(prev => ({...prev, [entry.id]: false})); }}
                    className={cn('text-xs px-2 py-0.5 rounded transition-colors',
                      !showEdited ? 'bg-[hsl(var(--accent))] text-[hsl(var(--accent-foreground))]' : 'text-[hsl(var(--steel))] hover:bg-[hsl(var(--surface))]')}
                  >{m.originalText}</button>
                </div>
              )}
              <div
                className="relative cursor-pointer whitespace-pre-wrap break-words rounded text-sm"
                role="button"
                tabIndex={0}
                aria-expanded={expandedId === entry.id}
                onClick={() => {
                  if (window.getSelection()?.toString()) return;
                  setExpandedId(expandedId === entry.id ? null : entry.id);
                }}
                onKeyDown={(event) => {
                  if (event.key !== "Enter" && event.key !== " ") return;
                  event.preventDefault();
                  setExpandedId(expandedId === entry.id ? null : entry.id);
                }}
                style={{ userSelect: "text", color: "hsl(var(--ink))" }}
              >
                {(() => {
                  if (audioOpen && audioPlayingEntryId === entry.id && audioTotalDuration > 0 && audioCurrentTime > 0) {
                    const progressRatio = Math.min(1, audioCurrentTime / audioTotalDuration);
                    const fullText = activeText;
                    let rawIdx = Math.floor(fullText.length * progressRatio);
                    if (rawIdx > 0 && rawIdx < fullText.length) {
                      const searchRange = fullText.slice(Math.max(0, rawIdx - 8), rawIdx + 8);
                      let bestIdx = rawIdx;
                      let bestDist = 999;
                      for (let i = 0; i < searchRange.length; i++) {
                        const ch = searchRange[i];
                        if (ch === ' ' || ch === '，' || ch === '。' || ch === ',' || ch === '.' || ch === '、' || ch === '！' || ch === '？' || ch === '；' || ch === '：') {
                          const absIdx = Math.max(0, rawIdx - 8) + i;
                          const dist = Math.abs(absIdx - rawIdx);
                          if (dist < bestDist) { bestDist = dist; bestIdx = absIdx + 1; }
                        }
                      }
                      rawIdx = bestIdx;
                    }
                    const displayText = expandedId === entry.id || fullText.length <= 120 ? fullText : `${fullText.slice(0, 120)}...`;
                    const highlightRatio = Math.min(1, rawIdx / fullText.length);
                    const highlightPct = highlightRatio * 100;
                    return (
                      <span style={{ position: "relative" }}>
                        <span style={{
                          background: `linear-gradient(to right, hsl(var(--primary) / 0.18) ${highlightPct}%, transparent ${highlightPct}%)`,
                          color: "hsl(var(--ink))",
                          borderRadius: 3,
                          transition: "background 0.08s linear",
                        }}>
                          {displayText}
                        </span>
                      </span>
                    );
                  }
                  return expandedId === entry.id || activeText.length <= 120 ? activeText : `${activeText.slice(0, 120)}...`;
                })()}
              </div>
            </>
          )}
        </div>

        {expandedId === entry.id && (
          <div className="mt-3 flex items-center gap-2 flex-wrap">
            <span className="text-xs" style={{ color: "hsl(var(--steel))" }}>{entry.model}</span>
            <Badge>{entry.provider}</Badge>
            <Badge>{displaySpeechLanguage(entry.language, uiLanguage)}</Badge>
            {entry.estimated_cost && entry.estimated_cost > 0 && (
              <Badge variant="warning">
                {"\u00a5"}{entry.estimated_cost.toFixed(4)}
              </Badge>
            )}
            {entry.polish_tokens && entry.polish_tokens > 0 && (
              <Badge variant="default">
                {entry.polish_tokens} tokens
              </Badge>
            )}
            <span className="text-xs" style={{ color: "hsl(var(--steel))" }}>{canRetry ? m.audioSavedLabel : m.noAudio}</span>
          </div>
        )}

        {/* Tags */}
        {(tags.length > 0 || addingTagToEntry === entry.id) && <div className="mt-2 flex items-center gap-1 flex-wrap">
          {tags.map((tag) => (
            <span
              key={tag}
              className="inline-flex items-center gap-1 text-[10px] px-1.5 py-0.5 rounded-full"
              style={{
                background: "hsl(var(--primary) / 0.1)",
                color: "hsl(var(--primary))",
                border: "1px solid hsl(var(--primary) / 0.2)",
              }}
            >
              <Tag size={8} />
              {tag}
              <button
                onClick={(e) => { e.stopPropagation(); handleRemoveTag(entry.id, tag); }}
                className="hover:opacity-70 transition-opacity focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[hsl(var(--ring))]"
                style={{ color: "hsl(var(--primary))" }}
                aria-label={`${m.delete} ${tag}`}
              >
                <X size={8} />
              </button>
            </span>
          ))}
          {addingTagToEntry === entry.id && (
            <form
              onSubmit={(e) => { e.preventDefault(); handleAddTag(entry.id, tagInputValue); }}
              className="inline-flex items-center"
            >
              <input
                type="text"
                value={tagInputValue}
                onChange={(e) => setTagInputValue(e.target.value)}
                onBlur={() => { if (!tagInputValue.trim()) setAddingTagToEntry(null); }}
                autoFocus
                aria-label={labels.addTag}
                placeholder={labels.tags}
                className="text-[10px] px-1.5 py-0.5 rounded border w-16"
                style={{
                  background: "hsl(var(--surface))",
                  borderColor: "hsl(var(--hairline))",
                  color: "hsl(var(--ink))",
                  outline: "none",
                }}
              />
            </form>
          )}
        </div>}

        {/* Audio player */}
        {entry.audio_path && audioOpen && (
          <div className="mt-2">
            <AudioPlayer
              audioPath={entry.audio_path}
              durationMs={entry.duration_ms ?? null}
              autoPlay
              playLabel={labels.play}
              pauseLabel={labels.pause}
              onTimeUpdate={(currentTime, duration) => {
                setAudioPlayingEntryId(entry.id);
                setAudioCurrentTime(currentTime);
                setAudioTotalDuration(duration);
              }}
            />
          </div>
        )}
      </Card>
  );
}
