import { expect, test } from 'bun:test';
import {
	evaluateMultiSession,
	parseFootprintOutput,
	parseLeaksOutput,
	parseSizeToBytes,
	parseVmmapSummary,
	type SessionRunReport,
} from './bench-sessions-check.ts';

function sampleReport(marginalMean: number, overrides: Partial<SessionRunReport> = {}): SessionRunReport {
	return {
		sessions: 6,
		marginal_footprint_mib: {
			mean: marginalMean,
			median: marginalMean,
			deltas: [marginalMean, marginalMean, marginalMean, marginalMean, marginalMean],
		},
		final_footprint_mib: 180 + marginalMean * 5,
		final_swapped_mib: 0,
		idle: {
			seconds: 15,
			wakeups_per_sec: 12.5,
			interrupt_wakeups_per_sec: 2.0,
			cpu_pct: 0.4,
			p_core_instruction_pct: 35.0,
			e_core_instruction_pct: 65.0,
			swap_delta_mib: 0,
		},
		leaks: { status: 'ok', leaks_count: 0, leaked_bytes: 0 },
		...overrides,
	};
}

test('parses footprint --swapped stdout for phys_footprint, dirty, and swapped totals', () => {
	const out = [
		'================================================================================',
		'rscode [12345]: 64-bit    Footprint: 120 MB (16384 bytes per page)',
		'================================================================================',
		'  Dirty  (Swapped)      Clean  Reclaimable    Regions    Category',
		'120 MB       4 MB      10 MB          0 B        500    TOTAL',
		'Auxiliary data:',
		'    phys_footprint: 124 MB',
	].join('\n');
	const parsed = parseFootprintOutput(out);
	expect(parsed.physFootprintBytes).toBe(124 * 1024 * 1024);
	expect(parsed.dirtyBytes).toBe(120 * 1024 * 1024);
	expect(parsed.swappedBytes).toBe(4 * 1024 * 1024);
});

test('parses leaks output for both ok and hardened-runtime restricted states', () => {
	expect(parseLeaksOutput('Process 1234: 0 leaks for 0 total leaked bytes.')).toEqual({
		status: 'ok',
		leaks_count: 0,
		leaked_bytes: 0,
	});
	expect(parseLeaksOutput('Process 1234: 3 leaks for 192 total leaked bytes.')).toEqual({
		status: 'ok',
		leaks_count: 3,
		leaked_bytes: 192,
	});
	expect(parseLeaksOutput('leaks: cannot examine process 1234 (hardened runtime)')).toEqual({
		status: 'restricted',
		leaks_count: null,
		leaked_bytes: null,
	});
});

test('parses vmmap --summary TOTAL and size units', () => {
	expect(parseSizeToBytes('512 KB')).toBe(512 * 1024);
	const vm = parseVmmapSummary('TOTAL  2.5G  400M  200M  16M  0K  0K  1200');
	expect(vm.totalDirtyMib).toBe(200);
	expect(vm.totalSwappedMib).toBe(16);
});

test('acceptance gate passes when marginal footprint is under 110 MiB and improves over baseline', () => {
	const before = sampleReport(98);
	const after = sampleReport(92);
	const res = evaluateMultiSession(after, before);
	expect(res.ok).toBe(true);
	expect(res.failures).toEqual([]);
});

test('acceptance gate fails when marginal footprint exceeds 110 MiB ceiling', () => {
	const after = sampleReport(118.4);
	const res = evaluateMultiSession(after);
	expect(res.ok).toBe(false);
	expect(res.failures[0]).toContain('exceeds ceiling 110 MiB');
});

test('acceptance gate fails on any marginal footprint regression against baseline', () => {
	const before = sampleReport(85);
	const after = sampleReport(86.5);
	const res = evaluateMultiSession(after, before);
	expect(res.ok).toBe(false);
	expect(res.failures[0]).toContain('regressed');
});

test('acceptance gate fails when leaks count increases over baseline', () => {
	const before = sampleReport(90, { leaks: { status: 'ok', leaks_count: 0, leaked_bytes: 0 } });
	const after = sampleReport(90, { leaks: { status: 'ok', leaks_count: 2, leaked_bytes: 128 } });
	const res = evaluateMultiSession(after, before);
	expect(res.ok).toBe(false);
	expect(res.failures[0]).toContain('leaks count regressed');
});
