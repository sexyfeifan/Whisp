import { Download, FileText, Upload, Loader2, Mic, Trash2 } from "lucide-react";
import { invoke } from "@tauri-apps/api/core";
import { openPath } from "@tauri-apps/plugin-opener";
import { Button } from "../ui/button";
import { translateShortcut, formatTemplate } from "../../lib/utils";
import type { AppSettings } from "../../types";
import type { UiLanguage } from "../../lib/constants";
import { HistoryActions } from "./HistoryActions";
import { getHistoryLabels } from "./labels";

interface HistoryToolbarProps {
  selectedIds: Set<number>;
  hasRecords: boolean;
  m: Record<string, string>;
  uiLanguage: UiLanguage;
  settings: AppSettings;
  startRecording: () => Promise<void>;
  deleteSelected: () => Promise<void>;
  handleUploadAudio: () => void;
  uploadingFile: boolean;
  handleBatchExport: (fmt: string) => Promise<void>;
  setShowClearConfirm: (show: boolean) => void;
}

export function HistoryToolbar({
  selectedIds, hasRecords, m, settings, uiLanguage, startRecording,
  deleteSelected, handleUploadAudio, uploadingFile,
  handleBatchExport,
  setShowClearConfirm,
}: HistoryToolbarProps) {
  const labels = getHistoryLabels(uiLanguage);
  const shortcut = translateShortcut(settings.shortcut || "");

  async function exportHistory() {
    try {
      const csv = await invoke<string>("export_history");
      const ts = new Date().toISOString().replace(/[:.]/g, "-").slice(0, 19);
      const path = await invoke<string>("save_export_to_file", { content: csv, filename: `whisp_history_${ts}.csv` });
      await openPath(path);
    } catch (error) {
      console.error("Export failed:", error);
    }
  }

  return (
    <div className="flex flex-wrap items-center justify-between gap-3 px-5 pt-6 pb-4 sm:px-8">
      <div>
        <h1 className="text-2xl font-semibold tracking-tight text-[hsl(var(--ink))]">{m.history}</h1>
        {!!shortcut && <p className="mt-1 text-xs text-[hsl(var(--steel))]">{formatTemplate(m.startHint, { shortcut })}</p>}
      </div>
      <div className="flex items-center gap-2">
        {selectedIds.size > 0 && (
          <Button variant="secondary" size="sm" onClick={deleteSelected}>{m.deleteSelected} ({selectedIds.size})</Button>
        )}
        <Button variant="primary" size="sm" className="gap-1.5" onClick={() => void startRecording()}>
          <Mic size={15} aria-hidden="true" /> {labels.record}
        </Button>
        <HistoryActions label={labels.more}>
          {(close) => (
            <>
              <button type="button" className="history-action" disabled={uploadingFile} onClick={() => { close(); handleUploadAudio(); }}>
                {uploadingFile ? <Loader2 size={14} className="animate-spin" /> : <Upload size={14} />} {m.uploadAudio}
              </button>
              <button type="button" className="history-action" disabled={!hasRecords} onClick={() => { close(); void exportHistory(); }}>
                <Download size={14} /> {m.exportHistory} (CSV)
              </button>
              {selectedIds.size > 0 && (
                <div className="history-action-group">
                  <span className="history-action-label">{m.exportHistory} ({selectedIds.size})</span>
                  {(["srt", "markdown", "csv", "json", "txt"] as const).map((fmt) => (
                    <button key={fmt} type="button" className="history-action" onClick={() => { close(); void handleBatchExport(fmt); }}>
                      <FileText size={14} /> {fmt === "markdown" ? "Markdown" : fmt.toUpperCase()}
                    </button>
                  ))}
                </div>
              )}
              <button type="button" className="history-action history-action-danger" disabled={!hasRecords} onClick={() => { close(); setShowClearConfirm(true); }}>
                <Trash2 size={14} /> {m.clearConfirmTitle}
              </button>
            </>
          )}
        </HistoryActions>
      </div>
    </div>
  );
}
