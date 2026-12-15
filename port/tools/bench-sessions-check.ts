#!/usr/bin/env bun
// Acceptance gate for the macOS multi-session benchmark (port/tools/bench-sessions).
// Enforces the hard PR rule (docs/performance.md):
//   1. Marginal physical footprint per additional session must stay <= MAX_MARGINAL_MIB (default 110 MiB; target 80-110 MiB).
//   2. When --baseline <before.json> is provided, marginal physical footprint per additional session MUST be reduced or
//      held invariant (after <= before + tolerance, default 0 MiB), and leaks count must not regress.
//
// Usage:
//   bun port/tools/bench-sessions-check.ts <after.json> [--baseline <before.json>] [--max-marginal 110] [--tolerance 0]
import { readFileSync } from 'node:fs';

export interface SessionRunReport {
	sessions: number;
	marginal_footprint_mib: {
		mean: number;
		median: number;
		deltas: number[];
	};
	final_footprint_mib: number;
	final_swapped_mib: number;
	idle: {
		seconds: number;
		wakeups_per_sec: number;
		interrupt_wakeups_per_sec: number;
		cpu_pct: number;
		p_core_instruction_pct: number | null;
		e_core_instruction_pct: number | null;
		swap_delta_mib: number;
	};
	leaks: {
		status: 'ok' | 'restricted' | 'error';
		leaks_count: number | null;
		leaked_bytes: number | null;
	};
}

export interface CheckOptions {
	maxMarginalMib?: number;
	toleranceMib?: number;
	maxIdleWakeupsPerSec?: number;
}

export interface CheckResult {
	ok: boolean;
	failures: string[];
	notes: string[];
}

export function evaluateMultiSession(after: SessionRunReport, baseline?: SessionRunReport, opts: CheckOptions = {}): CheckResult {
	const maxMarginal = opts.maxMarginalMib ?? 110;
	const tolerance = opts.toleranceMib ?? 0;
	const failures: string[] = [];
	const notes: string[] = [];

	if (!Number.isFinite(after.marginal_footprint_mib?.mean)) {
		failures.push('marginal_footprint_mib.mean is missing or non-finite');
	} else {
		const m = after.marginal_footprint_mib.mean;
		notes.push(`marginal_footprint_mean=${m.toFixed(2)} MiB/session (ceiling ${maxMarginal} MiB)`);
		if (m > maxMarginal) {
			failures.push(`marginal footprint ${m.toFixed(2)} MiB/session exceeds ceiling ${maxMarginal} MiB`);
		}
		if (baseline) {
			const b = baseline.marginal_footprint_mib.mean;
			const limit = b + tolerance;
			notes.push(`baseline_marginal_mean=${b.toFixed(2)} MiB/session (delta ${(m - b) >= 0 ? '+' : ''}${(m - b).toFixed(2)} MiB, limit ${limit.toFixed(2)} MiB)`);
			if (m > limit) {
				failures.push(`marginal footprint regressed: ${m.toFixed(2)} MiB/session > baseline ${b.toFixed(2)} MiB/session (+${tolerance} MiB tolerance)`);
			}
		}
	}

	if (opts.maxIdleWakeupsPerSec !== undefined && after.idle.wakeups_per_sec > opts.maxIdleWakeupsPerSec) {
		failures.push(`idle wakeups ${after.idle.wakeups_per_sec.toFixed(1)}/s exceeds limit ${opts.maxIdleWakeupsPerSec}/s`);
	}

	if (baseline && after.leaks.status === 'ok' && baseline.leaks.status === 'ok') {
		if ((after.leaks.leaks_count ?? 0) > (baseline.leaks.leaks_count ?? 0)) {
			failures.push(`leaks count regressed: ${after.leaks.leaks_count} > baseline ${baseline.leaks.leaks_count}`);
		}
	}

	return { ok: failures.length === 0, failures, notes };
}

export function parseSizeToBytes(raw: string): number {
	const m = raw.trim().match(/^([\d.]+)\s*(B|KB|KiB|MB|MiB|GB|GiB|K|M|G)$/i);
	if (!m) {
		throw new Error(`unrecognized size: ${raw}`);
	}
	const value = Number(m[1]);
	const unit = m[2].toUpperCase();
	switch (unit) {
		case 'B':
			return value;
		case 'K':
		case 'KB':
		case 'KIB':
			return value * 1024;
		case 'M':
		case 'MB':
		case 'MIB':
			return value * 1024 * 1024;
		case 'G':
		case 'GB':
		case 'GIB':
			return value * 1024 * 1024 * 1024;
		default:
			throw new Error(`unrecognized size unit: ${unit}`);
	}
}

export interface MemoryCategory {
	name: string;
	dirtyMib: number;
	swappedMib: number;
}

export interface PerPidBreakdown {
	pid: number;
	role: string;
	physFootprintMib: number;
	swappedMib: number;
	topCategories: MemoryCategory[];
}

export function parseFootprintOutput(output: string): {
	physFootprintBytes: number;
	dirtyBytes: number;
	swappedBytes: number;
	categories: MemoryCategory[];
} {
	let physFootprintBytes = 0;
	let dirtyBytes = 0;
	let swappedBytes = 0;
	const categories: MemoryCategory[] = [];

	const aux = output.match(/phys_footprint:\s*([\d.]+\s*[A-Za-z]+)/);
	if (aux) {
		physFootprintBytes = parseSizeToBytes(aux[1]);
	}
	for (const line of output.split('\n')) {
		const m = line.match(
			/^\s*([\d.]+\s*[A-Za-z]+)\s+([\d.]+\s*[A-Za-z]+)\s+[\d.]+\s*[A-Za-z]+\s+[\d.]+\s*[A-Za-z]+\s+\d+\s+(.+?)\s*$/
		);
		if (!m) continue;
		const dirty = parseSizeToBytes(m[1]);
		const swapped = parseSizeToBytes(m[2]);
		const name = m[3].trim();
		if (name === 'TOTAL') {
			dirtyBytes = dirty;
			swappedBytes = swapped;
		} else {
			categories.push({
				name,
				dirtyMib: Math.round((dirty / 1048576) * 100) / 100,
				swappedMib: Math.round((swapped / 1048576) * 100) / 100,
			});
		}
	}
	categories.sort((a, b) => (b.dirtyMib + b.swappedMib) - (a.dirtyMib + a.swappedMib));
	if (physFootprintBytes === 0 && dirtyBytes > 0) {
		physFootprintBytes = dirtyBytes;
	}
	return { physFootprintBytes, dirtyBytes, swappedBytes, categories };
}

export function parseLeaksOutput(output: string): { status: 'ok' | 'restricted' | 'error'; leaks_count: number | null; leaked_bytes: number | null } {
	const m = output.match(/(\d+)\s+leaks?\s+for\s+(\d+)\s+total\s+leaked\s+bytes/i);
	if (m) {
		return { status: 'ok', leaks_count: Number(m[1]), leaked_bytes: Number(m[2]) };
	}
	if (/cannot examine|not allowed|task_for_pid|hardened|get-task-allow|permission denied/i.test(output)) {
		return { status: 'restricted', leaks_count: null, leaked_bytes: null };
	}
	return { status: 'error', leaks_count: null, leaked_bytes: null };
}

export function parseVmmapSummary(output: string): { totalDirtyMib: number | null; totalSwappedMib: number | null; autoreleaseDirtyMib: number | null } {
	let totalDirtyMib: number | null = null;
	let totalSwappedMib: number | null = null;
	let autoreleaseDirtyMib: number | null = null;
	for (const line of output.split('\n')) {
		if (/^TOTAL\s+/.test(line.trim())) {
			const cols = line.trim().split(/\s+/);
			// Format: TOTAL  VIRTUAL  RESIDENT  DIRTY  SWAPPED  ...
			if (cols.length >= 5) {
				try {
					totalDirtyMib = parseSizeToBytes(cols[3]) / 1048576;
					totalSwappedMib = parseSizeToBytes(cols[4]) / 1048576;
				} catch {
					// ignore
				}
			}
		} else if (/autorelease|objc/i.test(line)) {
			const sizes = line.match(/[\d.]+[KMG]?\b/g);
			if (sizes && sizes.length >= 3) {
				try {
					autoreleaseDirtyMib = (autoreleaseDirtyMib ?? 0) + parseSizeToBytes(sizes[2]) / 1048576;
				} catch {
					// ignore
				}
			}
		}
	}
	return { totalDirtyMib, totalSwappedMib, autoreleaseDirtyMib };
}

if (import.meta.main) {
	const argv = process.argv.slice(2);
	let afterFile = '';
	let baselineFile: string | undefined;
	let maxMarginalMib = 110;
	let toleranceMib = 0;
	let maxIdleWakeupsPerSec: number | undefined;

	for (let i = 0; i < argv.length; i++) {
		const a = argv[i];
		if (a === '--baseline') {
			baselineFile = argv[++i];
		} else if (a === '--max-marginal') {
			maxMarginalMib = Number(argv[++i]);
		} else if (a === '--tolerance') {
			toleranceMib = Number(argv[++i]);
		} else if (a === '--max-idle-wakeups') {
			maxIdleWakeupsPerSec = Number(argv[++i]);
		} else if (!afterFile) {
			afterFile = a;
		}
	}

	if (!afterFile) {
		console.error('usage: bun port/tools/bench-sessions-check.ts <after.json> [--baseline <before.json>] [--max-marginal 110] [--tolerance 0]');
		process.exit(2);
	}

	const after = JSON.parse(readFileSync(afterFile, 'utf8')) as SessionRunReport;
	const baseline = baselineFile ? (JSON.parse(readFileSync(baselineFile, 'utf8')) as SessionRunReport) : undefined;
	const result = evaluateMultiSession(after, baseline, { maxMarginalMib, toleranceMib, maxIdleWakeupsPerSec });
	for (const note of result.notes) {
		console.log(`note: ${note}`);
	}
	for (const failure of result.failures) {
		console.log(`FAIL ${failure}`);
	}
	console.log(result.ok ? 'bench-sessions-check: PASS' : `bench-sessions-check: FAIL (${result.failures.length})`);
	process.exit(result.ok ? 0 : 1);
}
