export type StatisticsPeriod = "today" | "week" | "month";

export function calendarDay(date: Date, distance = 0): Date {
  return new Date(date.getFullYear(), date.getMonth(), date.getDate() + distance);
}

export function statisticsRange(period: StatisticsPeriod, today: Date) {
  const lastDay = calendarDay(today);
  const firstDay = period === "month"
    ? new Date(lastDay.getFullYear(), lastDay.getMonth(), 1)
    : calendarDay(lastDay, period === "week" ? -6 : 0);
  const end = calendarDay(lastDay, 1);
  const startSec = firstDay.getTime() / 1000;
  const endSec = end.getTime() / 1000;
  const bucketStarts: number[] = [];
  if (period === "today") {
    // Use elapsed hours so DST gaps and repeated hours yield the actual day length.
    for (let second = startSec; second < endSec; second += 3600) bucketStarts.push(second);
  } else {
    for (let day = firstDay; day < end; day = calendarDay(day, 1)) {
      bucketStarts.push(day.getTime() / 1000);
    }
  }
  return { startSec, endSec, bucketStarts, firstDay, lastDay };
}

export function formatUsageDuration(milliseconds: number, locale: string): string {
  const seconds = Math.round(milliseconds / 1000);
  const units = [
    { value: Math.floor(seconds / 3600), unit: "hour" },
    { value: Math.floor(seconds / 60) % 60, unit: "minute" },
    { value: seconds % 60, unit: "second" },
  ];
  const parts = units.filter(({ value }) => value > 0).slice(0, 2);
  return (parts.length > 0 ? parts : [{ value: 0, unit: "second" }])
    .map(({ value, unit }) => new Intl.NumberFormat(locale, { style: "unit", unit, unitDisplay: "short" }).format(value))
    .join(" ");
}
