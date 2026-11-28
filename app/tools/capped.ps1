<#
.SYNOPSIS
Runs a command (a cargo build) inside a Windows job object that caps the memory the whole build
may commit, and reports its wall time, peak commit and CPU time.

.DESCRIPTION
Every process the command starts (cargo, each rustc, build scripts, the linker) is in the job,
so the cap applies to all of them together: a runaway rustc (Slint's generated code once took
60 GB) gets an allocation failure at the cap instead of exhausting the machine. Builds normally
peak at 2-4 GB (app/README.md, "Building").

Output goes to the console, or to -Log (stdout and stderr together). The result is an object:
Seconds, PeakGB (all the build's processes at once), PeakProcessGB (the largest one), CpuSeconds
(user + kernel over every process), Processes, ExitCode, Foreign (the most rustc processes seen
at once that weren't the build's own: another build ran at the same time and the numbers are off).

.EXAMPLE
pwsh app/tools/capped.ps1 cargo build --release
pwsh app/tools/capped.ps1 -LimitGB 8 -Log build.log cargo build
#>
[CmdletBinding()]
param(
    # The cap on the build's total committed memory; 0 means no cap.
    [double] $LimitGB = 24,
    # Write the command's output here instead of the console.
    [string] $Log,
    [Parameter(Mandatory, Position = 0, ValueFromRemainingArguments)] [string[]] $Command
)
$ErrorActionPreference = 'Stop'

if (-not ('HangarJob' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Diagnostics;
using System.Runtime.InteropServices;

public static class HangarJob {
    [StructLayout(LayoutKind.Sequential)] struct BasicLimit {
        public long PerProcessUserTimeLimit, PerJobUserTimeLimit; public uint LimitFlags;
        public UIntPtr MinimumWorkingSetSize, MaximumWorkingSetSize; public uint ActiveProcessLimit;
        public UIntPtr Affinity; public uint PriorityClass, SchedulingClass;
    }
    [StructLayout(LayoutKind.Sequential)] struct IoCounters { public ulong R, W, O, RB, WB, OB; }
    [StructLayout(LayoutKind.Sequential)] struct ExtendedLimit {
        public BasicLimit Basic; public IoCounters Io;
        public UIntPtr ProcessMemoryLimit, JobMemoryLimit, PeakProcessMemoryUsed, PeakJobMemoryUsed;
    }
    [StructLayout(LayoutKind.Sequential)] struct Accounting {
        public long TotalUserTime, TotalKernelTime, ThisPeriodTotalUserTime, ThisPeriodTotalKernelTime;
        public uint TotalPageFaultCount, TotalProcesses, ActiveProcesses, TotalTerminatedProcesses;
    }
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)] struct StartupInfo {
        public int cb; public string lpReserved, lpDesktop, lpTitle;
        public int dwX, dwY, dwXSize, dwYSize, dwXCountChars, dwYCountChars, dwFillAttribute, dwFlags;
        public short wShowWindow, cbReserved2; public IntPtr lpReserved2, hStdInput, hStdOutput, hStdError;
    }
    [StructLayout(LayoutKind.Sequential)] struct ProcessInformation { public IntPtr hProcess, hThread; public int dwProcessId, dwThreadId; }

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)] static extern IntPtr CreateJobObjectW(IntPtr sa, string name);
    [DllImport("kernel32.dll", SetLastError = true)] static extern bool SetInformationJobObject(IntPtr job, int cls, ref ExtendedLimit info, int len);
    [DllImport("kernel32.dll", SetLastError = true)] static extern bool QueryInformationJobObject(IntPtr job, int cls, out ExtendedLimit info, int len, IntPtr ret);
    [DllImport("kernel32.dll", SetLastError = true)] static extern bool QueryInformationJobObject(IntPtr job, int cls, out Accounting info, int len, IntPtr ret);
    [DllImport("kernel32.dll", SetLastError = true)] static extern bool AssignProcessToJobObject(IntPtr job, IntPtr process);
    [DllImport("kernel32.dll", SetLastError = true)] static extern bool IsProcessInJob(IntPtr process, IntPtr job, out bool result);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern bool CreateProcessW(string app, System.Text.StringBuilder cmd, IntPtr pa, IntPtr ta, bool inherit, uint flags, IntPtr env, string cwd, ref StartupInfo si, out ProcessInformation pi);
    [DllImport("kernel32.dll")] static extern uint ResumeThread(IntPtr thread);
    [DllImport("kernel32.dll")] static extern uint WaitForSingleObject(IntPtr h, uint ms);
    [DllImport("kernel32.dll")] static extern bool GetExitCodeProcess(IntPtr h, out uint code);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);

    public class Result { public double Seconds, PeakGB, PeakProcessGB, CpuSeconds; public uint Processes, ExitCode; public int Foreign; }

    // Runs `commandLine` (through cmd.exe, so redirections work) in a new job; returns when it exits.
    public static Result Run(string commandLine, string cwd, double limitGB) {
        IntPtr job = CreateJobObjectW(IntPtr.Zero, null);
        if (job == IntPtr.Zero) throw new System.ComponentModel.Win32Exception();
        if (limitGB > 0) {
            var lim = new ExtendedLimit();
            lim.Basic.LimitFlags = 0x200; // JOB_OBJECT_LIMIT_JOB_MEMORY
            lim.JobMemoryLimit = new UIntPtr((ulong)(limitGB * 1024 * 1024 * 1024));
            if (!SetInformationJobObject(job, 9, ref lim, Marshal.SizeOf(lim))) throw new System.ComponentModel.Win32Exception();
        }
        var si = new StartupInfo(); si.cb = Marshal.SizeOf(si);
        ProcessInformation pi;
        var cmd = new System.Text.StringBuilder("cmd.exe /d /s /c \"" + commandLine + "\"");
        // CREATE_SUSPENDED: in the job before it can start anything.
        if (!CreateProcessW(null, cmd, IntPtr.Zero, IntPtr.Zero, true, 0x4, IntPtr.Zero, cwd, ref si, out pi))
            throw new System.ComponentModel.Win32Exception();
        if (!AssignProcessToJobObject(job, pi.hProcess)) throw new System.ComponentModel.Win32Exception();
        var sw = Stopwatch.StartNew();
        ResumeThread(pi.hThread);
        int foreign = 0;
        while (WaitForSingleObject(pi.hProcess, 1000) == 0x102) {
            int n = 0;
            foreach (var p in Process.GetProcessesByName("rustc")) {
                try { bool inJob; if (IsProcessInJob(p.Handle, job, out inJob) && !inJob) n++; } catch { }
                p.Dispose();
            }
            if (n > foreign) foreign = n;
        }
        sw.Stop();
        uint code; GetExitCodeProcess(pi.hProcess, out code);
        ExtendedLimit ext; QueryInformationJobObject(job, 9, out ext, Marshal.SizeOf(typeof(ExtendedLimit)), IntPtr.Zero);
        Accounting acc; QueryInformationJobObject(job, 1, out acc, Marshal.SizeOf(typeof(Accounting)), IntPtr.Zero);
        CloseHandle(pi.hThread); CloseHandle(pi.hProcess); CloseHandle(job);
        const double GB = 1024.0 * 1024 * 1024;
        return new Result {
            Seconds = sw.Elapsed.TotalSeconds, ExitCode = code, Foreign = foreign,
            PeakGB = ext.PeakJobMemoryUsed.ToUInt64() / GB, PeakProcessGB = ext.PeakProcessMemoryUsed.ToUInt64() / GB,
            CpuSeconds = (acc.TotalUserTime + acc.TotalKernelTime) / 1e7, Processes = acc.TotalProcesses,
        };
    }
}
'@
}

function Quote([string] $a) { if ($a -match '[\s"&|<>^]') { '"' + ($a -replace '"', '\"') + '"' } else { $a } }
$line = ($Command | ForEach-Object { Quote $_ }) -join ' '
if ($Log) {
    $Log = [IO.Path]::GetFullPath($Log, (Get-Location).Path)
    $line += " > `"$Log`" 2>&1"
}
$r = [HangarJob]::Run($line, (Get-Location).Path, $LimitGB)
[pscustomobject]@{
    Seconds       = [math]::Round($r.Seconds, 1)
    PeakGB        = [math]::Round($r.PeakGB, 2)
    PeakProcessGB = [math]::Round($r.PeakProcessGB, 2)
    CpuSeconds    = [math]::Round($r.CpuSeconds, 1)
    Processes     = $r.Processes
    ExitCode      = $r.ExitCode
    Foreign       = $r.Foreign
}
