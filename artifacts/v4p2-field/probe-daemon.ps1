# MTDSS daemon 剪切板链路探针(用户机执行;30 秒)
# 枚举 mtdss-* 命名管道 → hello → clipboard.sync_get / clipboard.capture_get / clipboard.copy 探测
$ErrorActionPreference = "Stop"
$pipes = [System.IO.Directory]::GetFiles("\\.\pipe\") | Where-Object { $_ -match 'mtdss-' }
if (-not $pipes) { Write-Output "NO_PIPE: 未发现 mtdss 管道(daemon 未运行?)"; exit }
foreach ($p in $pipes) {
  Write-Output "PIPE: $p"
  try {
    $client = New-Object System.IO.Pipes.NamedPipeClientStream(".", $p.Substring(9), [System.IO.Pipes.PipeDirection]::InOut)
    $client.Connect(3000)
    $r = New-Object System.IO.StreamReader($client)
    $w = New-Object System.IO.StreamWriter($client)
    $w.AutoFlush = $true
    function Call($id, $method, $params) {
      $req = @{ jsonrpc = "2.0"; id = $id; method = $method; params = $params } | ConvertTo-Json -Compress
      $w.WriteLine($req)
      $deadline = (Get-Date).AddSeconds(5)
      while ((Get-Date) -lt $deadline) {
        $line = $null
        try { if ($client.IsConnected) { $line = $r.ReadLine() } } catch { break }
        if ($line) { return $line }
        Start-Sleep -Milliseconds 100
      }
      return "TIMEOUT"
    }
    Write-Output ("hello -> " + (Call 1 "hello" @{}))
    Write-Output ("sync_get -> " + (Call 2 "clipboard.sync_get" @{}))
    Write-Output ("capture_get -> " + (Call 3 "clipboard.capture_get" @{}))
    $client.Close()
  } catch { Write-Output "PIPE_ERR: $($_.Exception.Message)" }
}
Write-Output "--- 探针完:三条都有 result=旧进程疑云排除,见 method not found=旧 daemon 实锤 ---"
