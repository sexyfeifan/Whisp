import { useState, useRef, useEffect, useCallback } from "react";
import { motion } from "framer-motion";
import { Mic, Search, Check, Tag, AlertCircle } from "lucide-react";
import { invoke } from "@tauri-apps/api/core";
import { openPath } from "@tauri-apps/plugin-opener";
import { Button } from "../components/ui/button";
import { Input } from "../components/ui/input";
import { FilterChip } from "../components/FilterChip";
import { Sidebar } from "../components/Sidebar";
import { Dialog, DialogContent, DialogHeader, DialogTitle, DialogDescription, DialogFooter } from "../components/ui/dialog";
import { HistoryToolbar, HistoryEntryCard, HistorySummaryModal, HistoryUploadDialog } from "../components/history";
import type { SummaryModalState } from "../components/history";
import type { UploadConfirmState } from "../components/history";
import { getHistoryLabels } from "../components/history/labels";
import type { AppState } from "../hooks/useApp";
import type { HistoryEntry } from "../types";
import { translateShortcut, formatTemplate } from "../lib/utils";
import { staggerContainer, staggerItem } from "../lib/constants";

function groupByTime(entries: HistoryEntry[], m: Record<string, string>): { label: string; entries: HistoryEntry[] }[] {
  const now = new Date();
  const today = new Date(now.getFullYear(), now.getMonth(), now.getDate());
  const yesterday = new Date(today); yesterday.setDate(yesterday.getDate() - 1);
  const weekAgo = new Date(today); weekAgo.setDate(weekAgo.getDate() - 7);

  const groups: Record<string, HistoryEntry[]> = { today: [], yesterday: [], week: [], earlier: [] };

  for (const entry of entries) {
    const date = new Date(entry.timestamp * 1000);
    if (date >= today) groups.today.push(entry);
    else if (date >= yesterday) groups.yesterday.push(entry);
    else if (date >= weekAgo) groups.week.push(entry);
    else groups.earlier.push(entry);
  }

  const todayLabel = m.today ?? "Today";
  const yesterdayLabel = m.yesterday ?? "Yesterday";
  const weekLabel = m.thisWeek ?? "This Week";
  const earlierLabel = m.earlier ?? "Earlier";

  return [
    { label: todayLabel, entries: groups.today },
    { label: yesterdayLabel, entries: groups.yesterday },
    { label: weekLabel, entries: groups.week },
    { label: earlierLabel, entries: groups.earlier },
  ].filter(g => g.entries.length > 0);
}

export function HistoryPage(app: AppState) {
  const {
    settings, stats, errorMsg, polishErrorMsg,
    settingsFeedback, searchQuery, setSearchQuery, statusFilter, setStatusFilter, tagFilter, setTagFilter,
    selectedIds, setSelectedIds, expandedId, setExpandedId, copied,
    retrying, hasMore, historyLoadState, deleteEntry, deleteSelected, clearHistory,
    retryEntry, copyText, loadHistory, m, uiLanguage,
    uploadingFile, transcribeFile,
    view, navItems, darkMode, setDarkMode,
    flushAutoSave, setView, history, startRecording, persistSettings, savingSettings,
  } = app;

  const [summaryModal, setSummaryModal] = useState<SummaryModalState | null>(null);
  const [showClearConfirm, setShowClearConfirm] = useState(false);
  const [uploadConfirm, setUploadConfirm] = useState<UploadConfirmState | null>(null);
  const [uploadStatus, setUploadStatus] = useState<{ type: "success" | "error"; message: string } | null>(null);
  const [showPolished, setShowPolished] = useState<Record<number, boolean>>({});
  const [openAudioId, setOpenAudioId] = useState<number | null>(null);
  const [audioPlayingEntryId, setAudioPlayingEntryId] = useState<number | null>(null);
  const [audioCurrentTime, setAudioCurrentTime] = useState(0);
  const [audioTotalDuration, setAudioTotalDuration] = useState(0);
  const [entryTags, setEntryTags] = useState<Record<number, string[]>>({});
  const [allTags, setAllTags] = useState<string[]>([]);
  const [addingTagToEntry, setAddingTagToEntry] = useState<number | null>(null);
  const [tagInputValue, setTagInputValue] = useState("");
  const [vocabularyDraft, setVocabularyDraft] = useState<string | null>(null);

  const fileInputRef = useRef<HTMLInputElement>(null);
  const tagLoadVersion = useRef(0);
  const labels = getHistoryLabels(uiLanguage);

  const handleUploadAudio = () => { fileInputRef.current?.click(); };

  const handleFileSelected = async (e: React.ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    if (!file) return;
    e.target.value = "";
    setUploadConfirm({ fileName: file.name, file });
  };

  const handleUploadConfirm = async (polish: boolean) => {
    if (!uploadConfirm) return;
    const { fileName, file } = uploadConfirm;
    setUploadConfirm(null);
    setUploadStatus(null);
    try {
      const reader = new FileReader();
      const base64 = await new Promise<string>((resolve, reject) => {
        reader.onload = () => {
          const result = reader.result as string;
          const base64Data = result.split(",")[1] || result;
          resolve(base64Data);
        };
        reader.onerror = reject;
        reader.readAsDataURL(file);
      });
      await transcribeFile(base64, fileName, polish);
      setUploadStatus({ type: "success", message: `✓ "${fileName}" ${polish ? m.uploadTranscribedWithPolish : m.uploadTranscribed}` });
    } catch (e) {
      console.error("Transcription failed:", e);
      setUploadStatus({ type: "error", message: `✕ "${fileName}" ${m.uploadFailed}: ${String(e).slice(0, 100)}` });
    }
    setTimeout(() => setUploadStatus(null), 5000);
  };

  const loadTags = useCallback(async () => {
    const version = ++tagLoadVersion.current;
    try {
      const ids = history.map((entry) => entry.id);
      const [tagsMap, tags] = await Promise.all([
        ids.length ? invoke<Record<number, string[]>>("get_tags_batch", { ids }) : {},
        invoke<string[]>("get_all_tags"),
      ]);
      if (version !== tagLoadVersion.current) return;
      setEntryTags(tagsMap ?? {});
      setAllTags(tags ?? []);
    } catch (e) { console.error("Failed to load tags:", e); }
  }, [history]);

  useEffect(() => { loadTags(); }, [loadTags]);

  const handleAddTag = async (entryId: number, tag: string) => {
    if (!tag.trim()) return;
    try {
      await invoke("add_tag", { entryId, tag: tag.trim() });
      setTagInputValue("");
      setAddingTagToEntry(null);
      await loadTags();
      if (tagFilter || searchQuery.trim()) await loadHistory();
    } catch (e) { console.error("Failed to add tag:", e); }
  };

  const handleRemoveTag = async (entryId: number, tag: string) => {
    try {
      await invoke("remove_tag", { entryId, tag });
      await loadTags();
      if (tagFilter || searchQuery.trim()) await loadHistory();
    } catch (e) { console.error("Failed to remove tag:", e); }
  };

  const handleBatchExport = async (fmt: string) => {
    const ids = Array.from(selectedIds);
    if (ids.length === 0) return;
    try {
      const content = await invoke<string>("export_entries_batch", { ids, format: fmt });
      const ext = fmt === "json" ? "json" : fmt === "csv" ? "csv" : fmt === "srt" ? "srt" : fmt === "md" || fmt === "markdown" ? "md" : "txt";
      const ts = new Date().toISOString().replace(/[:.]/g, "-").slice(0, 19);
      const filename = `whisp_export_${ts}.${ext}`;
      const path = await invoke<string>("save_export_to_file", { content, filename });
      await openPath(path);
    } catch (e) { console.error("Batch export failed:", e); }
  };

  if (!settings) return null;

  const local = settings.transcription_use_local_model;
  const vocabularyTerm = (vocabularyDraft ?? "").trim().normalize("NFC");
  const existingTerm = settings.vocabulary.some((term) => term.trim().normalize("NFC").toLowerCase() === vocabularyTerm.toLowerCase());
  const saveVocabularyTerm = async () => {
    if (!vocabularyTerm || existingTerm || savingSettings) return;
    const saved = await persistSettings({ vocabulary: [...settings.vocabulary, vocabularyTerm], vocabulary_enabled: true }, m.vocabularyAdded);
    if (saved) setVocabularyDraft(null);
  };

  const filterActive = Boolean(searchQuery.trim() || tagFilter || statusFilter !== "all");
  const resetFilters = () => {
    setSearchQuery("");
    setStatusFilter("all");
    setTagFilter(null);
  };

  const handleExport = async (entryId: number, fmt: string) => {
    try {
      const content = fmt === "json" || fmt === "txt"
        ? await invoke<string>("export_entries_batch", { ids: [entryId], format: fmt })
        : await invoke<string>("export_transcription", { entryId, format: fmt });
      const ext = fmt === "markdown" ? "md" : fmt;
      const ts = new Date().toISOString().replace(/[:.]/g, "-").slice(0, 19);
      const filename = `whisp_${ts}.${ext}`;
      const path = await invoke<string>("save_export_to_file", { content, filename });
      await openPath(path);
    } catch (e) { console.error("Export failed:", e); }
  };

  const handleSummary = async (entryId: number, text: string) => {
    setSummaryModal({ entry: { id: entryId, text }, loading: true });
    try {
      const result = await invoke<{ title: string; summary: string; todos: string[]; keywords: string[] }>("generate_summary", { entryId });
      setSummaryModal({ entry: { id: entryId, text }, result, loading: false });
    } catch (e: unknown) {
      const raw = String(e);
      const enhanced = raw.includes("404") || raw.includes("Not Found") || raw.includes("model")
        ? `${raw}\n\nHint: Your API provider may not support chat completions. The AI Summary feature requires a chat/completions endpoint (not just Whisper). Please verify your API settings include a compatible model.`
        : raw;
      setSummaryModal({ entry: { id: entryId, text }, loading: false, error: enhanced });
    }
  };

  return (
    <div className="flex h-screen" style={{ background: "hsl(var(--background))" }}>
      <Sidebar view={view} navItems={navItems} darkMode={darkMode} setDarkMode={setDarkMode} flushAutoSave={flushAutoSave} setView={setView} m={m} />
      <div className="flex-1 min-w-0 flex flex-col overflow-hidden">
        <HistoryToolbar
          selectedIds={selectedIds}
          hasRecords={stats.total > 0}
          m={m}
          uiLanguage={uiLanguage}
          settings={settings}
          startRecording={startRecording}
          deleteSelected={deleteSelected}
          handleUploadAudio={handleUploadAudio}
          uploadingFile={uploadingFile}
          handleBatchExport={handleBatchExport}
          setShowClearConfirm={setShowClearConfirm}
        />

        <input
          ref={fileInputRef}
          type="file"
          accept={local ? ".wav" : ".wav,.mp3,.m4a,.ogg,.flac,.webm,.aac,.wma,.opus"}
          style={{ display: "none" }}
          onChange={handleFileSelected}
        />

        {uploadStatus && (
          <div className="mx-8 mb-2 px-4 py-2 rounded-lg text-sm font-medium" style={{
            background: uploadStatus.type === "success" ? "hsl(var(--success) / 0.12)" : "hsl(var(--destructive) / 0.12)",
            color: uploadStatus.type === "success" ? "hsl(var(--success))" : "hsl(var(--destructive))",
            border: `1px solid ${uploadStatus.type === "success" ? "hsl(var(--success) / 0.28)" : "hsl(var(--destructive) / 0.28)"}`,
          }}>
            {uploadStatus.message}
          </div>
        )}

        <div className="px-5 pb-4 space-y-3 sm:px-8">
          {errorMsg && (
            <div className="px-3 py-2 rounded-lg text-xs whitespace-pre-wrap flex items-start gap-2" role="alert" style={{ background: "hsl(var(--destructive) / 0.1)", border: "1px solid hsl(var(--destructive) / 0.2)", color: "hsl(var(--destructive))" }}>
              <AlertCircle size={14} className="shrink-0 mt-0.5" aria-hidden="true" />
              <span>{errorMsg}</span>
            </div>
          )}
          {polishErrorMsg && (
            <div className="px-3 py-2 rounded-lg text-xs whitespace-pre-wrap flex items-start gap-2" role="alert" style={{ background: "hsl(var(--warning) / 0.1)", border: "1px solid hsl(var(--warning) / 0.2)", color: "hsl(var(--warning))" }}>
              <AlertCircle size={14} className="shrink-0 mt-0.5" aria-hidden="true" />
              <span>{polishErrorMsg}</span>
            </div>
          )}
          {settingsFeedback && (
            <div className="px-3 py-2 rounded-lg text-xs flex items-start gap-2" role="alert" style={{ background: settingsFeedback.tone === "success" ? "hsl(var(--success) / 0.1)" : "hsl(var(--destructive) / 0.1)", border: `1px solid ${settingsFeedback.tone === "success" ? "hsl(var(--success) / 0.2)" : "hsl(var(--destructive) / 0.2)"}`, color: settingsFeedback.tone === "success" ? "hsl(var(--success))" : "hsl(var(--destructive))" }}>
              {settingsFeedback.tone === "success" ? <Check size={14} className="shrink-0 mt-0.5" aria-hidden="true" /> : <AlertCircle size={14} className="shrink-0 mt-0.5" aria-hidden="true" />}
              <span>{settingsFeedback.message}</span>
            </div>
          )}
          <div className="relative">
            <span className="absolute left-3 top-1/2 -translate-y-1/2" style={{ color: "hsl(var(--steel))" }}>
              <Search size={14} />
            </span>
            <Input type="search" aria-label={m.searchPlaceholder} value={searchQuery} onChange={(event) => setSearchQuery(event.target.value)} placeholder={m.searchPlaceholder} className="pl-9" />
          </div>
          <div className="flex items-center gap-2 flex-wrap">
            <FilterChip active={statusFilter === "all"} label={m.filterAll} onClick={() => setStatusFilter("all")} />
            <FilterChip active={statusFilter === "success"} label={m.filterSuccess} onClick={() => setStatusFilter("success")} />
            <FilterChip active={statusFilter === "failed"} label={m.filterFailed} onClick={() => setStatusFilter("failed")} />
            {(allTags.length > 0 || tagFilter) && (
              <label className="ml-1 flex min-w-0 items-center gap-1 text-[hsl(var(--steel))]">
                <Tag size={13} aria-hidden="true" />
                <select className="history-tag-select" aria-label={labels.tags} value={tagFilter ?? ""} onChange={(event) => setTagFilter(event.target.value || null)}>
                  <option value="">{labels.allTags}</option>
                  {tagFilter && !allTags.includes(tagFilter) && <option value={tagFilter}>{tagFilter}</option>}
                  {allTags.map((tag) => <option key={tag} value={tag}>{tag}</option>)}
                </select>
              </label>
            )}
            {filterActive && <Button type="button" size="sm" variant="ghost" onClick={resetFilters}>{labels.resetFilters}</Button>}
          </div>
        </div>

        <div className="flex-1 overflow-y-auto px-5 pb-6 sm:px-8" aria-busy={historyLoadState === "loading" || historyLoadState === "loadingMore"}>
          {historyLoadState === "loading" ? (
            <p className="py-12 text-center text-sm text-[hsl(var(--steel))]" role="status">{m.loading}</p>
          ) : historyLoadState === "error" ? (
            <div className="py-12 text-center text-sm text-[hsl(var(--steel))]" role="alert">
              <p>{labels.loadError}</p>
              <Button className="mt-3" size="sm" variant="secondary" onClick={() => void loadHistory()}>{m.retry}</Button>
            </div>
          ) : history.length === 0 ? (
            !filterActive ? (
              <motion.div initial={{ opacity: 0, scale: 0.95 }} animate={{ opacity: 1, scale: 1 }} className="flex flex-col items-center justify-center py-16 text-center">
                <div className="w-16 h-16 rounded-2xl bg-[hsl(var(--surface))] flex items-center justify-center mb-4">
                  <Mic size={28} className="text-[hsl(var(--steel))]" />
                </div>
                <h3 className="text-lg font-semibold mb-2">{m.noHistory}</h3>
                <p className="text-sm text-[hsl(var(--steel))] max-w-xs">
                  {formatTemplate(m.startHint, { shortcut: translateShortcut(settings.shortcut || "") })}
                </p>
              </motion.div>
            ) : (
              <div className="text-center py-12">
                <p className="text-sm" style={{ color: "hsl(var(--steel))" }}>{m.noResults}</p>
              </div>
            )
          ) : (
            <motion.div key="history-list" initial={{ opacity: 0 }} animate={{ opacity: 1 }} variants={staggerContainer}>
              {groupByTime(history, m).map((group) => (
                <motion.div key={group.label} variants={staggerItem} className="relative mb-5 focus-within:z-20">
                  <h3 className="mb-2 px-1 text-xs font-semibold text-[hsl(var(--stone))]">{group.label}</h3>
                  <div className="space-y-2">
                    {group.entries.map((entry) => (
                      <HistoryEntryCard
                        key={entry.id}
                        entry={entry}
                        selectedIds={selectedIds}
                        setSelectedIds={setSelectedIds}
                        expandedId={expandedId}
                        setExpandedId={setExpandedId}
                        copied={copied}
                        showPolished={showPolished}
                        setShowPolished={setShowPolished}
                        entryTags={entryTags}
                        addingTagToEntry={addingTagToEntry}
                        setAddingTagToEntry={setAddingTagToEntry}
                        tagInputValue={tagInputValue}
                        setTagInputValue={setTagInputValue}
                        handleAddTag={handleAddTag}
                        handleRemoveTag={handleRemoveTag}
                        handleExport={handleExport}
                        handleSummary={handleSummary}
                        retrying={retrying}
                        retryEntry={retryEntry}
                        deleteEntry={deleteEntry}
                        copyText={copyText}
                        openAudioId={openAudioId}
                        onOpenAudio={(id) => {
                          setOpenAudioId(id);
                          setAudioPlayingEntryId(null);
                          setAudioCurrentTime(0);
                          setAudioTotalDuration(0);
                        }}
                        audioPlayingEntryId={audioPlayingEntryId}
                        audioCurrentTime={audioCurrentTime}
                        audioTotalDuration={audioTotalDuration}
                        setAudioPlayingEntryId={setAudioPlayingEntryId}
                        setAudioCurrentTime={setAudioCurrentTime}
                        setAudioTotalDuration={setAudioTotalDuration}
                        m={m}
                        uiLanguage={uiLanguage}
                        onAddVocabulary={(text) => setVocabularyDraft(text.length <= 80 && !/[\r\n]/.test(text) ? text : "")}
                      />
                    ))}
                  </div>
                </motion.div>
              ))}
              {hasMore && (
                <Button variant="secondary" className="w-full py-2" disabled={historyLoadState === "loadingMore"} onClick={() => void loadHistory(false)}>
                  {historyLoadState === "loadingMore" ? m.loading : m.loadMore}
                </Button>
              )}
            </motion.div>
          )}
        </div>
      </div>

      <HistorySummaryModal summaryModal={summaryModal} setSummaryModal={setSummaryModal} m={m} />

      <Dialog open={vocabularyDraft !== null} onOpenChange={(open) => { if (!open && !savingSettings) setVocabularyDraft(null); }}>
        <DialogContent>
          <DialogHeader><DialogTitle>{m.addToVocabulary}</DialogTitle></DialogHeader>
          <form onSubmit={(event) => { event.preventDefault(); void saveVocabularyTerm(); }}>
            <label className="block space-y-1.5 text-sm">
              <span>{m.vocabularyTerm}</span>
              <Input autoFocus value={vocabularyDraft ?? ""} maxLength={80} onChange={(event) => setVocabularyDraft(event.target.value)} />
            </label>
            {existingTerm && <p role="status" className="mt-2 text-xs text-[hsl(var(--steel))]">{m.vocabularyAlreadyAdded}</p>}
            <DialogFooter>
              <Button type="button" variant="ghost" disabled={savingSettings} onClick={() => setVocabularyDraft(null)}>{m.cancel}</Button>
              <Button type="submit" variant="primary" disabled={savingSettings || !vocabularyTerm || existingTerm}>{savingSettings ? m.saving : m.save}</Button>
            </DialogFooter>
          </form>
        </DialogContent>
      </Dialog>

      <Dialog open={showClearConfirm} onOpenChange={setShowClearConfirm}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>{m.clearConfirmTitle ?? "Clear All History?"}</DialogTitle>
            <DialogDescription>{m.clearConfirmDesc ?? "This will permanently delete all transcription records. This action cannot be undone."}</DialogDescription>
          </DialogHeader>
          <DialogFooter>
            <Button variant="ghost" size="sm" onClick={() => setShowClearConfirm(false)}>
              {m.cancel ?? "Cancel"}
            </Button>
            <Button variant="danger" size="sm" onClick={async () => { await clearHistory(); setShowClearConfirm(false); }}>
              {m.clearConfirm ?? "Confirm Clear"}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      <HistoryUploadDialog
        uploadConfirm={uploadConfirm}
        setUploadConfirm={setUploadConfirm}
        handleUploadConfirm={handleUploadConfirm}
        local={local}
        m={m}
      />
    </div>
  );
}
