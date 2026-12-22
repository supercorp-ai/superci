# A PC that runs jobs, for the app's pictures: joined, serving (its status fresh for ten minutes), two jobs running, a
# disk that needs a look, and three jobs it ran.
param([string]$SuperCI)
$folder = Join-Path $SuperCI host
New-Item -ItemType Directory -Force $folder | Out-Null
'{"joins":[]}' | Set-Content -NoNewline (Join-Path $folder host.json)
$now = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
$at = $now + 600000
@"
{"state":"on","at_ms":$at,"version":"0.27.0",
 "joins":[{"plane":"https://ci.acme.example","host":"h1","runner":"computers","state":"on"}],
 "room":{"jobs":2,"linux_jobs":2,"cpus":8,"memory_mb":16384,"job_cpus":4,"job_memory_mb":8192,"free_disk_gb":12,
   "notes":["No jobs: this computer has 12 GB free on its disk, and a job needs 60 GB."]},
 "running":[{"name":"j1","os":"linux","cpu":4,"memory_mb":16384,"repo":"acme/app","title":"build (ubuntu)","started_ms":$($now - 95000)},
            {"name":"j2","os":"linux","cpu":2,"memory_mb":8192,"repo":"acme/app","title":"lint","started_ms":$($now - 12000)}]}
"@ | Set-Content -NoNewline (Join-Path $folder status.json)
$logs = Join-Path $folder logs
New-Item -ItemType Directory -Force $logs | Out-Null
$day = [DateTime]::UtcNow.AddHours(-2)
$jobs = @(@("build", "Succeeded", 125), @("test (2)", "Failed", 340), @("docs", "Canceled", 18))
$i = 0
foreach ($j in $jobs) {
  $start = $day.AddMinutes(-10 * $i).ToString("yyyy-MM-dd HH:mm:ss")
  $end = $day.AddMinutes(-10 * $i).AddSeconds($j[2]).ToString("yyyy-MM-dd HH:mm:ss")
  "SuperCI allocation 4 16384 60`n${start}Z: Running job: $($j[0])`nSuperCI run acme/app 4$i QWNtZQ==`n${end}Z: Job $($j[0]) completed with result: $($j[1])`n" |
    Set-Content -NoNewline (Join-Path $logs "job-$i.log")
  $i++
}
# (The failed job's steps, as a real one's host kept them.)
Copy-Item -Recurse (Join-Path $PSScriptRoot ../../fixtures/job.steps) (Join-Path $logs job-1.steps)
