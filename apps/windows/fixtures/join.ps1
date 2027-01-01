# The stand-in superci-host's join: its code shows for three seconds, then this PC is let in, by a workspace that is not
# connected to GitHub yet (its status says so, as its control plane said it, and is fresh for ten minutes). One at
# "gone" does not answer.
$plane = [regex]::Match(($args -join " "), "https://[^ ""]+").Value
if ($plane -like "*gone*") { [Console]::Error.WriteLine("The control plane at $plane did not answer."); exit 1 }
$folder = Join-Path $env:SUPERCI_HOME host
$now = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
"{`"state`":`"joining`",`"plane`":`"$plane`",`"code`":`"WXYZ-2345`",`"at_ms`":$now}" | Set-Content -NoNewline (Join-Path $folder joining.json)
Start-Sleep 3
Remove-Item (Join-Path $folder joining.json)
'{"joins":[]}' | Set-Content -NoNewline (Join-Path $folder host.json)
@"
{"state":"on","at_ms":$($now + 600000),"version":"0.27.0","running":[],"image":{"state":"made"},
 "joins":[{"plane":"$plane","host":"h1","runner":"computers","state":"on","name":"Acme",
   "lacks":[{"what":"github","title":"Acme is not connected to GitHub yet","detail":"No jobs can come until it is.","button":"Connect GitHub","page":"$plane/connect/github"}]}],
 "room":{"jobs":2,"linux_jobs":2,"cpus":8,"memory_mb":16384,"job_cpus":4,"job_memory_mb":16384,"free_disk_gb":120,"notes":[]},
 "takes":{"linux":34359738368,"downloads":0,"caches":0,"jobs":0,"all":34359738368}}
"@ | Set-Content -NoNewline (Join-Path $folder status.json)
