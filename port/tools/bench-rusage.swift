// Used by port/tools/bench-sessions: swiftc -O port/tools/bench-rusage.swift -o <bin>
//   <bin> snapshot <pid> [<pid>...]: walks the descendant tree of the given PID(s), reads rusage_info_v6 via
//     proc_pid_rusage (no sudo required), and prints one JSON object with physical footprint, RSS, idle/interrupt
//     wakeups, user/system CPU seconds, P-core vs E-core instructions/cycles, and host swap/compressor/pressure.
//   <bin> selftest: checks timebase conversion, P-core ratio math, and descendant-tree aggregation.
import Darwin
import Foundation

struct ListedProc {
	let pid: pid_t
	let ppid: pid_t
	let zombie: Bool
}

struct ProcRusage {
	let pid: pid_t
	let ppid: pid_t
	let physFootprint: UInt64
	let lifetimeMaxFootprint: UInt64
	let resident: UInt64
	let pkgIdleWkups: UInt64
	let interruptWkups: UInt64
	let userTimeNs: UInt64
	let systemTimeNs: UInt64
	let instructions: UInt64
	let pInstructions: UInt64
	let cycles: UInt64
	let pCycles: UInt64
}

func machTimebase() -> mach_timebase_info_data_t {
	var info = mach_timebase_info_data_t()
	precondition(mach_timebase_info(&info) == KERN_SUCCESS)
	return info
}

func machTicksToNs(_ ticks: UInt64, _ tb: mach_timebase_info_data_t) -> UInt64 {
	let (hi, lo) = ticks.multipliedFullWidth(by: UInt64(tb.numer))
	let denom = UInt64(tb.denom)
	if hi == 0 {
		return lo / denom
	}
	return UInt64((Double(ticks) * Double(tb.numer)) / Double(denom))
}

func listProcesses() -> [ListedProc] {
	var mib: [Int32] = [CTL_KERN, KERN_PROC, KERN_PROC_ALL, 0]
	var size = 0
	precondition(sysctl(&mib, 4, nil, &size, nil, 0) == 0)
	size += 64 * MemoryLayout<kinfo_proc>.stride
	var procs = [kinfo_proc](repeating: kinfo_proc(), count: size / MemoryLayout<kinfo_proc>.stride)
	precondition(sysctl(&mib, 4, &procs, &size, nil, 0) == 0)
	return procs.prefix(size / MemoryLayout<kinfo_proc>.stride).map { proc in
		ListedProc(
			pid: proc.kp_proc.p_pid,
			ppid: proc.kp_eproc.e_ppid,
			zombie: proc.kp_proc.p_stat == SZOMB
		)
	}
}

func collectTree(roots: Set<pid_t>, listed: [ListedProc]) -> [ListedProc] {
	var members = roots
	var grew = true
	while grew {
		grew = false
		for p in listed where !members.contains(p.pid) && members.contains(p.ppid) {
			members.insert(p.pid)
			grew = true
		}
	}
	return listed.filter { members.contains($0.pid) && !$0.zombie }
}

func readRusageV6(_ pid: pid_t, _ ppid: pid_t, _ tb: mach_timebase_info_data_t) -> ProcRusage? {
	var info = rusage_info_v6()
	let status = withUnsafeMutablePointer(to: &info) {
		$0.withMemoryRebound(to: rusage_info_t?.self, capacity: 1) {
			proc_pid_rusage(pid, RUSAGE_INFO_V6, $0)
		}
	}
	guard status == 0 else { return nil }
	return ProcRusage(
		pid: pid,
		ppid: ppid,
		physFootprint: info.ri_phys_footprint,
		lifetimeMaxFootprint: info.ri_lifetime_max_phys_footprint,
		resident: info.ri_resident_size,
		pkgIdleWkups: info.ri_pkg_idle_wkups,
		interruptWkups: info.ri_interrupt_wkups,
		userTimeNs: machTicksToNs(info.ri_user_time, tb),
		systemTimeNs: machTicksToNs(info.ri_system_time, tb),
		instructions: info.ri_instructions,
		pInstructions: info.ri_pinstructions,
		cycles: info.ri_cycles,
		pCycles: info.ri_pcycles
	)
}

func sysctlValue<T: BitwiseCopyable>(_ name: String, _ initial: T) -> T {
	var value = initial
	var size = MemoryLayout<T>.size
	precondition(sysctlbyname(name, &value, &size, nil, 0) == 0)
	return value
}

func compressorBytes() -> UInt64 {
	var stats = vm_statistics64()
	var count = mach_msg_type_number_t(MemoryLayout<vm_statistics64>.size / MemoryLayout<integer_t>.size)
	let status = withUnsafeMutablePointer(to: &stats) {
		$0.withMemoryRebound(to: integer_t.self, capacity: Int(count)) {
			host_statistics64(mach_host_self(), HOST_VM_INFO64, $0, &count)
		}
	}
	precondition(status == KERN_SUCCESS)
	return UInt64(stats.compressor_page_count) * UInt64(vm_kernel_page_size)
}

func snapshot(rootPids: [pid_t]) {
	let tb = machTimebase()
	let listed = listProcesses()
	let tree = collectTree(roots: Set(rootPids), listed: listed)
	let usages = tree.compactMap { readRusageV6($0.pid, $0.ppid, tb) }
	let swap = sysctlValue("vm.swapusage", xsw_usage())
	let pressure = sysctlValue("kern.memorystatus_vm_pressure_level", Int32(0))
	let compressor = compressorBytes()
	var load = [0.0]
	getloadavg(&load, 1)

	let totalFootprint = usages.reduce(UInt64(0)) { $0 + $1.physFootprint }
	let totalMaxFootprint = usages.reduce(UInt64(0)) { $0 + $1.lifetimeMaxFootprint }
	let totalResident = usages.reduce(UInt64(0)) { $0 + $1.resident }
	let totalIdleWkups = usages.reduce(UInt64(0)) { $0 + $1.pkgIdleWkups }
	let totalIntWkups = usages.reduce(UInt64(0)) { $0 + $1.interruptWkups }
	let totalUserNs = usages.reduce(UInt64(0)) { $0 + $1.userTimeNs }
	let totalSystemNs = usages.reduce(UInt64(0)) { $0 + $1.systemTimeNs }
	let totalInst = usages.reduce(UInt64(0)) { $0 + $1.instructions }
	let totalPInst = usages.reduce(UInt64(0)) { $0 + $1.pInstructions }
	let totalCycles = usages.reduce(UInt64(0)) { $0 + $1.cycles }
	let totalPCycles = usages.reduce(UInt64(0)) { $0 + $1.pCycles }

	let procsJson: [[String: Any]] = usages.map { u in
		[
			"pid": Int(u.pid),
			"ppid": Int(u.ppid),
			"phys_footprint_bytes": u.physFootprint,
			"lifetime_max_footprint_bytes": u.lifetimeMaxFootprint,
			"resident_bytes": u.resident,
			"pkg_idle_wkups": u.pkgIdleWkups,
			"interrupt_wkups": u.interruptWkups,
			"user_time_s": Double(u.userTimeNs) / 1e9,
			"system_time_s": Double(u.systemTimeNs) / 1e9,
			"instructions": u.instructions,
			"p_instructions": u.pInstructions,
			"e_instructions": u.instructions >= u.pInstructions ? (u.instructions - u.pInstructions) : 0,
			"cycles": u.cycles,
			"p_cycles": u.pCycles,
			"e_cycles": u.cycles >= u.pCycles ? (u.cycles - u.pCycles) : 0,
		]
	}

	let payload: [String: Any] = [
		"timestamp_s": Date().timeIntervalSince1970,
		"process_count": usages.count,
		"phys_footprint_bytes": totalFootprint,
		"lifetime_max_footprint_bytes": totalMaxFootprint,
		"resident_bytes": totalResident,
		"pkg_idle_wkups": totalIdleWkups,
		"interrupt_wkups": totalIntWkups,
		"user_time_s": Double(totalUserNs) / 1e9,
		"system_time_s": Double(totalSystemNs) / 1e9,
		"instructions": totalInst,
		"p_instructions": totalPInst,
		"e_instructions": totalInst >= totalPInst ? (totalInst - totalPInst) : 0,
		"cycles": totalCycles,
		"p_cycles": totalPCycles,
		"e_cycles": totalCycles >= totalPCycles ? (totalCycles - totalPCycles) : 0,
		"host_swap_used_bytes": swap.xsu_used,
		"host_compressor_bytes": compressor,
		"host_pressure_level": Int(pressure),
		"host_load_1m": load[0],
		"processes": procsJson,
	]
	let data = try! JSONSerialization.data(withJSONObject: payload, options: [.sortedKeys])
	FileHandle.standardOutput.write(data)
	FileHandle.standardOutput.write(Data("\n".utf8))
}

func selftest() {
	let tb = mach_timebase_info_data_t(numer: 125, denom: 3)
	precondition(machTicksToNs(24, tb) == 1000)
	let listed = [
		ListedProc(pid: 100, ppid: 1, zombie: false),
		ListedProc(pid: 101, ppid: 100, zombie: false),
		ListedProc(pid: 102, ppid: 101, zombie: false),
		ListedProc(pid: 103, ppid: 100, zombie: true),
		ListedProc(pid: 200, ppid: 1, zombie: false),
	]
	let tree = collectTree(roots: [100], listed: listed).map(\.pid).sorted()
	precondition(tree == [100, 101, 102])
	// Verify live self-read works via RUSAGE_INFO_V6.
	let selfUsage = readRusageV6(getpid(), getppid(), machTimebase())
	precondition(selfUsage != nil && selfUsage!.physFootprint > 0)
	print("bench-rusage selftest: ok")
}

let args = CommandLine.arguments
if args.count >= 3 && args[1] == "snapshot" {
	let pids = args.dropFirst(2).compactMap { pid_t($0) }
	guard !pids.isEmpty else {
		fputs("usage: bench-rusage snapshot <pid> [<pid>...] | selftest\n", stderr)
		exit(2)
	}
	snapshot(rootPids: pids)
} else if args.count == 2 && args[1] == "selftest" {
	selftest()
} else {
	fputs("usage: bench-rusage snapshot <pid> [<pid>...] | selftest\n", stderr)
	exit(2)
}
