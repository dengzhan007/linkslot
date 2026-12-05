param(
    [Parameter(Mandatory = $true)][string]$Pids
)

# 四开期间的热键宿主：裸键 1/2/3/4 分别把 P1..P4 提到前台。
# 由启动器以隐藏窗口方式拉起，四个 slot 实例都退出后自己结束（热键随之注销）。
. (Join-Path $PSScriptRoot 'SlotWin.ps1')

# Start-Process -ArgumentList 不会按逗号拆参数，传进来的是 "111,222,333,444"
# 这一个字符串；这里自己拆，逗号或空格都认。
$ids = @($Pids -split '[,\s]+' | Where-Object { $_ } | ForEach-Object { [int]$_ })
if ($ids.Count -ne 4) { throw "需要 -Pids pid1,pid2,pid3,pid4（收到 '$Pids'）" }
exit [SlotHotkeys]::Run($ids)
