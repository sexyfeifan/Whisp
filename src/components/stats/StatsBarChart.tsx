interface StatsBarChartProps {
  bucketStarts: number[];
  counts: number[];
  hourly: boolean;
  locale: string;
  chartLabel: string;
}

export function StatsBarChart({ bucketStarts, counts, hourly, locale, chartLabel }: StatsBarChartProps) {
  const number = new Intl.NumberFormat(locale);
  const compact = new Intl.NumberFormat(locale, { notation: "compact", maximumFractionDigits: 1 });
  const time = new Intl.DateTimeFormat(locale, hourly
    ? { hour: "2-digit", minute: "2-digit", hourCycle: "h23" }
    : { month: "numeric", day: "numeric" });
  const preciseTime = new Intl.DateTimeFormat(locale, hourly
    ? { hour: "2-digit", minute: "2-digit", hourCycle: "h23", timeZoneName: "short" }
    : { month: "long", day: "numeric" });
  const marks = bucketStarts.map((start, index) => ({ time: new Date(start * 1000), count: counts[index] }));
  const step = Math.max(1, Math.ceil(Math.max(...counts) / 3));
  const ceiling = step * 3;
  const tickIndices = marks.length <= 4
    ? marks.map((_, index) => index)
    : Array.from({ length: 4 }, (_, index) => Math.round((marks.length - 1) * index / 3));

  return (
    <div className="usage-chart">
      <div className="usage-chart-scale" aria-hidden="true">
        {[ceiling, 2 * step, step, 0].map((tick) => <span key={tick}>{compact.format(tick)}</span>)}
      </div>
      <div className="usage-chart-plot">
        <div className="usage-chart-guides" aria-hidden="true"><span /><span /><span /><span /></div>
        <ol className="usage-chart-bars" aria-label={chartLabel}
          style={{ gridTemplateColumns: `repeat(${marks.length}, minmax(0, 1fr))` }}>
          {marks.map((mark) => {
            const label = preciseTime.format(mark.time) + " · " + number.format(mark.count);
            return (
              <li key={mark.time.getTime()} title={label}>
                <span className="sr-only">{label}</span>
                <span className="usage-chart-bar" aria-hidden="true"
                  style={{ blockSize: `${100 * mark.count / ceiling}%` }} />
              </li>
            );
          })}
        </ol>
        <div className="usage-chart-dates" aria-hidden="true">
          {tickIndices.map((index) => (
            <span key={index} style={{ left: `${(index + 0.5) * 100 / marks.length}%` }}>
              {time.format(marks[index].time)}
            </span>
          ))}
        </div>
      </div>
    </div>
  );
}
