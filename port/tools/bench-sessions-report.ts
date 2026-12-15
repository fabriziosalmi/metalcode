#!/usr/bin/env bun
// Generates a standalone, zero-dependency HTML dashboard (tables + inline SVG charts + per-session curves)
// from a JSONL history of macOS multi-session benchmark runs produced by port/tools/bench-sessions.
//
// Usage:
//   bun port/tools/bench-sessions-report.ts [--history port/results/macos-sessions-history.jsonl]
//                                           [--html ~/Desktop/rscode-bench-history.html]
import { appendFileSync, existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { dirname, join } from 'node:path';
import type { PerPidBreakdown, SessionRunReport } from './bench-sessions-check.ts';

export interface HistoryEntry extends SessionRunReport {
	label: string;
	commit: string;
	commit_subject: string;
	timestamp: string;
	app: string;
	gate_ok: boolean;
	gate_failures: string[];
	max_marginal_mib: number;
	per_pid?: PerPidBreakdown[];
	vmmap: { totalDirtyMib: number | null; totalSwappedMib: number | null; autoreleaseDirtyMib: number | null };
	host_pressure_level: number;
	host_load_1m: number;
	steps: Array<{
		session: number;
		folder: string;
		rusage_footprint_mib: number;
		footprint_cmd_mib: number;
		swapped_mib: number;
		rss_mib: number;
		process_count: number;
		delta_mib: number | null;
	}>;
}

export function loadHistory(historyPath: string): HistoryEntry[] {
	if (!existsSync(historyPath)) return [];
	return readFileSync(historyPath, 'utf8')
		.split('\n')
		.map(l => l.trim())
		.filter(Boolean)
		.map(l => JSON.parse(l) as HistoryEntry);
}

export function appendHistory(historyPath: string, entry: HistoryEntry): HistoryEntry[] {
	mkdirSync(dirname(historyPath), { recursive: true });
	appendFileSync(historyPath, `${JSON.stringify(entry)}\n`);
	return loadHistory(historyPath);
}

function esc(s: string): string {
	return s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');
}

function fmt(n: number | null | undefined, digits = 1): string {
	if (n === null || n === undefined || !Number.isFinite(n)) return '—';
	return n.toFixed(digits);
}

function fmtDelta(cur: number, base: number, unit = '', lowerIsBetter = true): string {
	const d = cur - base;
	if (!Number.isFinite(d) || Math.abs(d) < 0.005) return `<span class="delta neutral">0${unit}</span>`;
	const pct = base !== 0 ? (d / base) * 100 : 0;
	const good = lowerIsBetter ? d < 0 : d > 0;
	const cls = good ? 'good' : 'bad';
	const sign = d > 0 ? '+' : '';
	return `<span class="delta ${cls}">${sign}${d.toFixed(1)}${unit} (${sign}${pct.toFixed(1)}%)</span>`;
}

const PALETTE = ['#ef4444', '#f59e0b', '#3b82f6', '#8b5cf6', '#10b981', '#06b6d4', '#ec4899', '#84cc16'];

function svgLineChart(opts: {
	title: string;
	unit: string;
	labels: string[];
	series: Array<{ name: string; color: string; values: Array<number | null> }>;
	threshold?: { value: number; label: string; color: string };
	targetBand?: { low: number; high: number; label: string };
}): string {
	const W = 560;
	const H = 230;
	const padL = 54;
	const padR = 20;
	const padT = 24;
	const padB = 42;
	const plotW = W - padL - padR;
	const plotH = H - padT - padB;

	const allVals = opts.series.flatMap(s => s.values.filter((v): v is number => v !== null && Number.isFinite(v)));
	if (opts.threshold) allVals.push(opts.threshold.value);
	if (opts.targetBand) allVals.push(opts.targetBand.high);
	const maxVal = Math.max(10, ...allVals) * 1.12;
	const minVal = 0;
	const span = maxVal - minVal || 1;

	const xOf = (i: number) =>
		opts.labels.length <= 1 ? padL + plotW / 2 : padL + (i / (opts.labels.length - 1)) * plotW;
	const yOf = (v: number) => padT + plotH - ((v - minVal) / span) * plotH;

	const gridLines: string[] = [];
	for (let g = 0; g <= 4; g++) {
		const v = (maxVal * g) / 4;
		const y = yOf(v);
		gridLines.push(
			`<line x1="${padL}" y1="${y.toFixed(1)}" x2="${W - padR}" y2="${y.toFixed(1)}" stroke="#1e293b" stroke-width="1"/>` +
				`<text x="${padL - 8}" y="${(y + 4).toFixed(1)}" text-anchor="end" fill="#94a3b8" font-size="10">${v.toFixed(0)}</text>`
		);
	}

	let bandSvg = '';
	if (opts.targetBand) {
		const yTop = yOf(opts.targetBand.high);
		const yBot = yOf(opts.targetBand.low);
		bandSvg =
			`<rect x="${padL}" y="${yTop.toFixed(1)}" width="${plotW}" height="${Math.max(1, yBot - yTop).toFixed(1)}" fill="#10b981" fill-opacity="0.12"/>` +
			`<text x="${W - padR - 4}" y="${(yTop + 12).toFixed(1)}" text-anchor="end" fill="#34d399" font-size="10">${esc(opts.targetBand.label)}</text>`;
	}

	let threshSvg = '';
	if (opts.threshold) {
		const y = yOf(opts.threshold.value);
		threshSvg =
			`<line x1="${padL}" y1="${y.toFixed(1)}" x2="${W - padR}" y2="${y.toFixed(1)}" stroke="${opts.threshold.color}" stroke-width="1.5" stroke-dasharray="5,4"/>` +
			`<text x="${padL + 6}" y="${(y - 5).toFixed(1)}" fill="${opts.threshold.color}" font-size="10" font-weight="600">${esc(opts.threshold.label)}</text>`;
	}

	const xLabels = opts.labels
		.map((lbl, i) => {
			const x = xOf(i);
			return `<text x="${x.toFixed(1)}" y="${H - 14}" text-anchor="middle" fill="#cbd5e1" font-size="10">${esc(lbl)}</text>`;
		})
		.join('');

	const seriesSvg = opts.series
		.map(s => {
			const pts: Array<{ x: number; y: number; v: number; lbl: string }> = [];
			s.values.forEach((v, i) => {
				if (v !== null && Number.isFinite(v)) {
					pts.push({ x: xOf(i), y: yOf(v), v, lbl: opts.labels[i] ?? String(i) });
				}
			});
			const path = pts.map((p, idx) => `${idx === 0 ? 'M' : 'L'}${p.x.toFixed(1)},${p.y.toFixed(1)}`).join(' ');
			const dots = pts
				.map(
					p =>
						`<circle cx="${p.x.toFixed(1)}" cy="${p.y.toFixed(1)}" r="4" fill="${s.color}" stroke="#0f172a" stroke-width="1.5"><title>${esc(s.name)} @ ${esc(p.lbl)}: ${p.v.toFixed(1)} ${esc(opts.unit)}</title></circle>` +
						`<text x="${p.x.toFixed(1)}" y="${(p.y - 8).toFixed(1)}" text-anchor="middle" fill="${s.color}" font-size="9" font-weight="600">${p.v.toFixed(0)}</text>`
				)
				.join('');
			return (pts.length > 1 ? `<path d="${path}" fill="none" stroke="${s.color}" stroke-width="2.2"/>` : '') + dots;
		})
		.join('');

	const legend = opts.series
		.map(
			s =>
				`<span class="legend-item"><span class="legend-dot" style="background:${s.color}"></span>${esc(s.name)}</span>`
		)
		.join('');

	return `
	<div class="chart-card">
		<div class="chart-header">
			<h3>${esc(opts.title)}</h3>
			<span class="unit">${esc(opts.unit)}</span>
		</div>
		<svg viewBox="0 0 ${W} ${H}" class="chart-svg" role="img" aria-label="${esc(opts.title)}">
			${gridLines.join('')}
			${bandSvg}
			${threshSvg}
			${seriesSvg}
			${xLabels}
		</svg>
		<div class="legend">${legend}</div>
	</div>`;
}

export function renderHistoryHtml(entries: HistoryEntry[]): string {
	const latest = entries[entries.length - 1];
	const baseline = entries[0];
	const labels = entries.map((e, idx) => e.label || `Run ${idx}`);
	const maxSessions = Math.max(1, ...entries.map(e => e.steps.length));
	const sessionLabels = Array.from({ length: maxSessions }, (_, i) => `S${i + 1}`);

	const marginalChart = svgLineChart({
		title: 'Marginal Footprint per Added Session',
		unit: 'MiB / session',
		labels,
		series: [
			{ name: 'Mean Marginal', color: '#38bdf8', values: entries.map(e => e.marginal_footprint_mib.mean) },
			{ name: 'Median Marginal', color: '#a78bfa', values: entries.map(e => e.marginal_footprint_mib.median) },
		],
		threshold: { value: 110, label: 'Hard Ceiling: 110 MiB/session', color: '#ef4444' },
		targetBand: { low: 80, high: 110, label: 'Target 80–110 MiB' },
	});

	const sessionCurveChart = svgLineChart({
		title: 'Cumulative Physical Footprint (Session 1 → N)',
		unit: 'MiB total',
		labels: sessionLabels,
		series: entries.map((e, idx) => ({
			name: `${e.label} (${e.commit.slice(0, 7)})`,
			color: PALETTE[idx % PALETTE.length],
			values: sessionLabels.map((_, si) => e.steps[si]?.footprint_cmd_mib ?? null),
		})),
	});

	const idleChart = svgLineChart({
		title: 'Idle Wakeups & CPU (All Sessions Open)',
		unit: 'wakeups/s · CPU %',
		labels,
		series: [
			{ name: 'Pkg Idle Wakeups/s', color: '#f59e0b', values: entries.map(e => e.idle.wakeups_per_sec) },
			{ name: 'Interrupt Wakeups/s', color: '#fb7185', values: entries.map(e => e.idle.interrupt_wakeups_per_sec) },
			{ name: 'Idle CPU %', color: '#34d399', values: entries.map(e => e.idle.cpu_pct) },
		],
	});

	const coreChart = svgLineChart({
		title: 'Apple Silicon P-Core vs E-Core Instructions (Idle)',
		unit: '% instructions',
		labels,
		series: [
			{ name: 'P-Core %', color: '#f97316', values: entries.map(e => e.idle.p_core_instruction_pct) },
			{ name: 'E-Core %', color: '#22c55e', values: entries.map(e => e.idle.e_core_instruction_pct) },
		],
	});

	const kpis = latest
		? `
	<section class="kpi-grid">
		<div class="kpi-card ${latest.gate_ok ? 'kpi-ok' : 'kpi-fail'}">
			<div class="kpi-label">Marginal Footprint (${esc(latest.label)})</div>
			<div class="kpi-value">${fmt(latest.marginal_footprint_mib.mean)} <span>MiB/sess</span></div>
			<div class="kpi-sub">vs Baseline: ${fmtDelta(latest.marginal_footprint_mib.mean, baseline.marginal_footprint_mib.mean, ' MiB')} · Gate: <strong>${latest.gate_ok ? 'PASS' : 'FAIL'}</strong></div>
		</div>
		<div class="kpi-card">
			<div class="kpi-label">Total Footprint (${latest.sessions} sessions)</div>
			<div class="kpi-value">${fmt(latest.final_footprint_mib, 0)} <span>MiB</span></div>
			<div class="kpi-sub">vs Baseline: ${fmtDelta(latest.final_footprint_mib, baseline.final_footprint_mib, ' MiB')} · Swapped: ${fmt(latest.final_swapped_mib, 1)} MiB</div>
		</div>
		<div class="kpi-card">
			<div class="kpi-label">Idle Wakeups &amp; CPU</div>
			<div class="kpi-value">${fmt(latest.idle.wakeups_per_sec)} <span>wk/s</span></div>
			<div class="kpi-sub">CPU ${fmt(latest.idle.cpu_pct)}% · P-Core ${fmt(latest.idle.p_core_instruction_pct)}% / E-Core ${fmt(latest.idle.e_core_instruction_pct)}%</div>
		</div>
		<div class="kpi-card">
			<div class="kpi-label">Swap Delta &amp; Leaks</div>
			<div class="kpi-value">${latest.leaks.status === 'ok' ? `${latest.leaks.leaks_count} leaks` : esc(latest.leaks.status)}</div>
			<div class="kpi-sub">Leaked: ${latest.leaks.leaked_bytes ?? '—'} B · Swap Δ: ${fmt(latest.idle.swap_delta_mib)} MiB · Procs: ${latest.steps[latest.steps.length - 1]?.process_count ?? '—'}</div>
		</div>
	</section>`
		: '';

	const rows = entries
		.map((e, idx) => {
			const finalProcs = e.steps[e.steps.length - 1]?.process_count ?? 0;
			const leaksTxt =
				e.leaks.status === 'ok' ? `${e.leaks.leaks_count} (${e.leaks.leaked_bytes} B)` : e.leaks.status;
			const badge = e.gate_ok
				? `<span class="badge pass">PASS</span>`
				: `<span class="badge fail">FAIL</span><div class="muted">${esc(e.gate_failures.join('; '))}</div>`;
			return `
			<tr>
				<td><strong>${esc(e.label)}</strong><div class="muted">${esc(e.timestamp.slice(0, 19).replace('T', ' '))}</div></td>
				<td><code>${esc(e.commit.slice(0, 7))}</code><div class="muted">${esc(e.commit_subject.slice(0, 56))}</div></td>
				<td class="num">${e.sessions}</td>
				<td class="num"><strong>${fmt(e.marginal_footprint_mib.mean)}</strong><div class="muted">med ${fmt(e.marginal_footprint_mib.median)}</div></td>
				<td class="num">${idx === 0 ? '<span class="delta neutral">baseline</span>' : fmtDelta(e.marginal_footprint_mib.mean, baseline.marginal_footprint_mib.mean, ' MiB')}</td>
				<td class="num">${fmt(e.final_footprint_mib, 0)} MiB<div class="muted">${finalProcs} procs</div></td>
				<td class="num">${fmt(e.final_swapped_mib)} / Δ${fmt(e.idle.swap_delta_mib)}</td>
				<td class="num">${fmt(e.idle.wakeups_per_sec)} / ${fmt(e.idle.interrupt_wakeups_per_sec)}</td>
				<td class="num">${fmt(e.idle.cpu_pct)}%</td>
				<td class="num">${fmt(e.idle.p_core_instruction_pct, 0)}% / ${fmt(e.idle.e_core_instruction_pct, 0)}%</td>
				<td class="num">${fmt(e.vmmap.totalDirtyMib)} / ${fmt(e.vmmap.autoreleaseDirtyMib, 2)}</td>
				<td class="num">${esc(leaksTxt)}</td>
				<td>${badge}</td>
			</tr>`;
		})
		.join('');

	const details = entries
		.map(
			(e, idx) => `
		<details ${idx === entries.length - 1 ? 'open' : ''}>
			<summary><strong>${esc(e.label)}</strong> — <code>${esc(e.commit.slice(0, 7))}</code> (${esc(e.commit_subject)}) · Marginal ${fmt(e.marginal_footprint_mib.mean)} MiB/sess · Total ${fmt(e.final_footprint_mib, 0)} MiB</summary>
			<table class="sub-table">
				<thead><tr><th>Session</th><th>Repository</th><th class="num">footprint --swapped</th><th class="num">rusage v6</th><th class="num">Delta</th><th class="num">Swapped</th><th class="num">RSS</th><th class="num">Procs</th></tr></thead>
				<tbody>
					${e.steps
						.map(
							st => `<tr>
						<td>#${st.session}</td>
						<td><code>${esc(st.folder)}</code></td>
						<td class="num">${fmt(st.footprint_cmd_mib, 1)} MiB</td>
						<td class="num">${fmt(st.rusage_footprint_mib, 1)} MiB</td>
						<td class="num">${st.delta_mib === null ? '—' : `${st.delta_mib >= 0 ? '+' : ''}${fmt(st.delta_mib, 1)} MiB`}</td>
						<td class="num">${fmt(st.swapped_mib, 1)} MiB</td>
						<td class="num">${fmt(st.rss_mib, 1)} MiB</td>
						<td class="num">${st.process_count}</td>
					</tr>`
						)
						.join('')}
				</tbody>
			</table>
			${
				e.per_pid && e.per_pid.length > 0
					? `<table class="sub-table">
				<thead><tr><th>PID</th><th>Role</th><th class="num">phys_footprint</th><th class="num">Swapped</th><th>Top 5 Memory Categories (Dirty)</th></tr></thead>
				<tbody>
					${e.per_pid
						.map(
							p => `<tr>
						<td><code>${p.pid}</code></td>
						<td><strong>${esc(p.role)}</strong></td>
						<td class="num">${fmt(p.physFootprintMib, 1)} MiB</td>
						<td class="num">${fmt(p.swappedMib, 1)} MiB</td>
						<td class="muted">${esc(p.topCategories.map(c => `${c.name}: ${c.dirtyMib} MiB`).join(' · '))}</td>
					</tr>`
						)
						.join('')}
				</tbody>
			</table>`
					: ''
			}
		</details>`
		)
		.join('');

	return `<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8"/>
<meta name="viewport" content="width=device-width, initial-scale=1"/>
<title>RSCode macOS Multi-Session Benchmark History</title>
<style>
	:root { color-scheme: dark; --bg: #0b1120; --panel: #111827; --border: #1f2937; --text: #e5e7eb; --muted: #94a3b8; }
	* { box-sizing: border-box; }
	body { margin: 0; padding: 24px 28px 48px; background: var(--bg); color: var(--text); font: 13px/1.5 -apple-system, BlinkMacSystemFont, "SF Pro Text", system-ui, sans-serif; }
	header { display: flex; justify-content: space-between; align-items: baseline; flex-wrap: wrap; gap: 12px; margin-bottom: 20px; border-bottom: 1px solid var(--border); padding-bottom: 14px; }
	h1 { margin: 0; font-size: 20px; font-weight: 700; letter-spacing: -0.02em; }
	h2 { margin: 26px 0 12px; font-size: 15px; font-weight: 600; color: #f8fafc; }
	.subtitle { color: var(--muted); font-size: 12px; }
	.kpi-grid { display: grid; grid-template-columns: repeat(auto-fit, minmax(230px, 1fr)); gap: 14px; margin-bottom: 22px; }
	.kpi-card { background: var(--panel); border: 1px solid var(--border); border-radius: 10px; padding: 14px 16px; }
	.kpi-card.kpi-ok { border-color: #10b98166; }
	.kpi-card.kpi-fail { border-color: #ef444466; }
	.kpi-label { color: var(--muted); font-size: 11px; text-transform: uppercase; letter-spacing: 0.05em; }
	.kpi-value { font-size: 26px; font-weight: 700; margin: 4px 0; color: #f8fafc; }
	.kpi-value span { font-size: 13px; font-weight: 500; color: var(--muted); }
	.kpi-sub { font-size: 11.5px; color: var(--muted); }
	.charts-grid { display: grid; grid-template-columns: repeat(auto-fit, minmax(460px, 1fr)); gap: 16px; margin-bottom: 24px; }
	.chart-card { background: var(--panel); border: 1px solid var(--border); border-radius: 10px; padding: 14px 16px; }
	.chart-header { display: flex; justify-content: space-between; align-items: baseline; margin-bottom: 6px; }
	.chart-header h3 { margin: 0; font-size: 13.5px; font-weight: 600; }
	.unit { font-size: 11px; color: var(--muted); }
	.chart-svg { width: 100%; height: auto; display: block; }
	.legend { display: flex; flex-wrap: wrap; gap: 12px; margin-top: 6px; font-size: 11px; color: var(--muted); }
	.legend-item { display: inline-flex; align-items: center; gap: 5px; }
	.legend-dot { width: 9px; height: 9px; border-radius: 50%; display: inline-block; }
	.table-wrap { overflow-x: auto; background: var(--panel); border: 1px solid var(--border); border-radius: 10px; }
	table { width: 100%; border-collapse: collapse; font-size: 12px; }
	th, td { padding: 9px 10px; border-bottom: 1px solid var(--border); text-align: left; vertical-align: top; }
	th { background: #0f172a; color: #94a3b8; font-weight: 600; font-size: 11px; text-transform: uppercase; letter-spacing: 0.03em; white-space: nowrap; }
	.num { text-align: right; font-variant-numeric: tabular-nums; white-space: nowrap; }
	.muted { color: var(--muted); font-size: 11px; }
	code { font-family: ui-monospace, "SF Mono", Menlo, monospace; font-size: 11.5px; color: #93c5fd; }
	.badge { display: inline-block; padding: 2px 8px; border-radius: 999px; font-size: 11px; font-weight: 700; }
	.badge.pass { background: #064e3b; color: #6ee7b7; }
	.badge.fail { background: #7f1d1d; color: #fca5a5; }
	.delta.good { color: #34d399; font-weight: 600; }
	.delta.bad { color: #f87171; font-weight: 600; }
	.delta.neutral { color: var(--muted); }
	details { background: var(--panel); border: 1px solid var(--border); border-radius: 8px; padding: 10px 14px; margin-bottom: 10px; }
	summary { cursor: pointer; font-size: 12.5px; }
	.sub-table { margin-top: 10px; }
	.sub-table th { background: transparent; }
</style>
</head>
<body>
	<header>
		<div>
			<h1>RSCode — macOS Multi-Session Benchmark History</h1>
			<div class="subtitle">Target: marginal physical footprint &lt; 80–110 MiB/session across 6 simultaneous repos · footprint --swapped + proc_pid_rusage v6 + vmmap + leaks</div>
		</div>
		<div class="subtitle">Runs recorded: <strong>${entries.length}</strong> · Updated: ${esc(new Date().toISOString().slice(0, 19).replace('T', ' '))} UTC</div>
	</header>
	${kpis}
	<section class="charts-grid">
		${marginalChart}
		${sessionCurveChart}
		${idleChart}
		${coreChart}
	</section>
	<h2>Sprint History Table</h2>
	<div class="table-wrap">
		<table>
			<thead>
				<tr>
					<th>Sprint</th>
					<th>Commit</th>
					<th class="num">Sess</th>
					<th class="num">Marginal MiB/s</th>
					<th class="num">Δ vs Baseline</th>
					<th class="num">Total Footprint</th>
					<th class="num">Swap / Δ MiB</th>
					<th class="num">Idle / Int wk/s</th>
					<th class="num">Idle CPU</th>
					<th class="num">P / E Core</th>
					<th class="num">vmmap Dirty / AR</th>
					<th class="num">Leaks</th>
					<th>Gate</th>
				</tr>
			</thead>
			<tbody>${rows}</tbody>
		</table>
	</div>
	<h2>Per-Session Breakdown by Sprint</h2>
	${details}
</body>
</html>`;
}

export function writeHistoryReport(historyPath: string, htmlPath: string): void {
	const entries = loadHistory(historyPath);
	mkdirSync(dirname(htmlPath), { recursive: true });
	writeFileSync(htmlPath, renderHistoryHtml(entries));
}

if (import.meta.main) {
	const argv = process.argv.slice(2);
	let historyPath = process.env.HISTORY ?? join(process.cwd(), 'port/results/macos-sessions-history.jsonl');
	let htmlPath = process.env.HTML_OUT ?? join(homedir(), 'Desktop/rscode-bench-history.html');
	for (let i = 0; i < argv.length; i++) {
		if (argv[i] === '--history') historyPath = argv[++i];
		else if (argv[i] === '--html') htmlPath = argv[++i];
	}
	writeHistoryReport(historyPath, htmlPath);
	console.log(`bench-sessions-report: wrote ${htmlPath} from ${historyPath}`);
}
