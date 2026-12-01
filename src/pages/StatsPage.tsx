import { useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { Sidebar } from "../components/Sidebar";
import { Button } from "../components/ui/button";
import { StatsBarChart } from "../components/stats/StatsBarChart";
import { statisticsLabels } from "../components/stats/labels";
import { calendarDay, formatUsageDuration, statisticsRange, type StatisticsPeriod } from "../components/stats/range";
import { localeMap } from "../lib/constants";
import type { AppState } from "../hooks/useApp";
import "../components/stats/statistics.css";

interface UsageStatistics {
  total: number;
  success: number;
  duration_ms: number;
  local_completed: number;
  cloud_completed: number;
  unknown_completed: number;
  estimated_cost_usd: number | null;
  polish_tokens: number | null;
  daily: number[];
}

type StatisticsResult = { range: ReturnType<typeof statisticsRange> } & (
  | { status: "loading" | "error" }
  | { status: "ready"; data: UsageStatistics }
);

const PERIODS: StatisticsPeriod[] = ["today", "week", "month"];

export function StatsPage(app: AppState) {
  const { history, m, uiLanguage, view, navItems, darkMode, setDarkMode, flushAutoSave, setView } = app;
  const labels = statisticsLabels[uiLanguage] ?? statisticsLabels["zh-CN"];
  const locale = localeMap[uiLanguage] ?? localeMap["zh-CN"];
  const [period, setPeriod] = useState<StatisticsPeriod>("week");
  const [today, setToday] = useState(() => calendarDay(new Date()).getTime());
  const [revision, setRevision] = useState(0);
  const [result, setResult] = useState<StatisticsResult>();
  const range = useMemo(() => statisticsRange(period, new Date(today)), [period, today]);

  useEffect(() => {
    const refreshDay = () => { setToday(calendarDay(new Date()).getTime()); };
    const timer = window.setInterval(refreshDay, 30_000);
    window.addEventListener("focus", refreshDay);
    let active = true;
    const unlisten = listen("history-updated", () => {
      if (!active) return;
      refreshDay();
      setRevision((current) => current + 1);
    }).catch(() => undefined);
    return () => {
      active = false;
      window.clearInterval(timer);
      window.removeEventListener("focus", refreshDay);
      void unlisten.then((stop) => stop?.());
    };
  }, []);

  useEffect(() => {
    let active = true;
    const { startSec, endSec, bucketStarts } = range;
    setResult((current) =>
      current?.status === "ready" && current.range === range
        ? current
        : { range, status: "loading" }
    );
    invoke<UsageStatistics>("get_usage_statistics", { startSec, endSec, bucketStarts })
      .then((data) => {
        if (active) setResult({ range, status: "ready", data });
      })
      .catch(() => {
        if (active) setResult({ range, status: "error" });
      });
    return () => { active = false; };
  }, [range, revision, history]);

  const current = result?.range === range ? result : undefined;
  const data = current?.status === "ready" ? current.data : undefined;
  const number = new Intl.NumberFormat(locale);
  const displayDate = new Intl.DateTimeFormat(locale, { year: "numeric", month: "short", day: "numeric" });
  const dateRange = range.firstDay.getTime() === range.lastDay.getTime()
    ? displayDate.format(range.firstDay)
    : displayDate.format(range.firstDay) + " – " + displayDate.format(range.lastDay);
  const successRate = new Intl.NumberFormat(locale, { style: "percent", maximumFractionDigits: 1 });
  const currency = new Intl.NumberFormat(locale, { style: "currency", currency: "USD", maximumFractionDigits: 4 });
  const estimatedCost = data?.estimated_cost_usd;
  const cost = estimatedCost == null
    ? "—"
    : estimatedCost > 0 && estimatedCost < 0.0001
      ? "< " + currency.format(0.0001)
      : currency.format(estimatedCost);

  return (
    <div className="flex h-screen">
      <Sidebar
        view={view}
        navItems={navItems}
        darkMode={darkMode}
        setDarkMode={setDarkMode}
        flushAutoSave={flushAutoSave}
        setView={setView}
        m={m}
      />
      <main className="usage-page">
        <div className="usage-content">
          <header className="usage-header">
            <div>
              <h1>{m.stats}</h1>
              <p className="usage-date-range">{dateRange}</p>
            </div>
            <div role="group" className="usage-periods" aria-label={labels.period}>
              {PERIODS.map((value) => (
                <button
                  key={value}
                  type="button"
                  aria-pressed={period === value}
                  onClick={() => setPeriod(value)}
                >
                  {labels[value]}
                </button>
              ))}
            </div>
          </header>

          {current?.status === "error" ? (
            <div className="usage-notice usage-panel">
              <p role="alert">{labels.loadError}</p>
              <Button variant="secondary" size="sm" onClick={() => setRevision((value) => value + 1)}>{m.retry}</Button>
            </div>
          ) : data ? (
            <>
              <dl className="usage-metrics usage-panel">
                <div>
                  <dt>{labels.records}</dt>
                  <dd>{number.format(data.total)}</dd>
                </div>
                <div>
                  <dt>{labels.successRate}</dt>
                  <dd>{data.total > 0 ? successRate.format(data.success / data.total) : "—"}</dd>
                </div>
                <div>
                  <dt>{labels.duration}</dt>
                  <dd>{data.total > 0 && data.duration_ms <= 0 ? "—" : formatUsageDuration(data.duration_ms, locale)}</dd>
                </div>
              </dl>

              <div className="usage-report">
                <section className="usage-panel usage-trend" aria-labelledby="usage-trend-title">
                  <h2 id="usage-trend-title">{labels.trend}</h2>
                  {data.total > 0 ? (
                    <StatsBarChart
                      bucketStarts={range.bucketStarts}
                      counts={data.daily}
                      hourly={period === "today"}
                      locale={locale}
                      chartLabel={labels.trend}
                    />
                  ) : (
                    <p className="usage-no-trend">{labels.empty}</p>
                  )}
                </section>

                <section className="usage-panel usage-origin" aria-labelledby="usage-origin-title">
                  <h2 id="usage-origin-title">{labels.finalSource}</h2>
                  <p className="usage-source-note">{labels.completedOnly}</p>
                  <dl className="usage-origins">
                    <div><dt>{labels.local}</dt><dd>{number.format(data.local_completed)}</dd></div>
                    <div><dt>{labels.cloud}</dt><dd>{number.format(data.cloud_completed)}</dd></div>
                    {data.unknown_completed > 0 && (
                      <div><dt>{labels.unknown}</dt><dd>{number.format(data.unknown_completed)}</dd></div>
                    )}
                  </dl>
                </section>
              </div>

              <dl className="usage-footnotes">
                <div>
                  <dt title={labels.estimateScope}>{labels.estimatedCost}</dt>
                  <dd>{cost}</dd>
                </div>
                <div><dt>{labels.polishTokens}</dt><dd>{data.polish_tokens == null ? "—" : number.format(data.polish_tokens)}</dd></div>
              </dl>
            </>
          ) : (
            <div className="usage-notice usage-panel" role="status">{m.loading}</div>
          )}
        </div>
      </main>
    </div>
  );
}
