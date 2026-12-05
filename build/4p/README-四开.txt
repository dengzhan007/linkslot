linkSlot PC 四开测试包 v1.1.20
===============================

用途
----
在一台 Windows PC 上同时开四个 linkSlot 窗口，验证 FC 四人联机（Four Score）。

包里已经带好：
  - slot.exe                     Windows 桌面版前端
  - fceumm_libretro.dll          FC 模拟器核心（Windows x64）
  - sdcard\                      卡根模板：已放入 FC 卡带和核心
  - start-4p.bat                 一键四开

怎么用
------
1. 把整个文件夹拷到本地桌面（路径里可以有中文，但不要放在只读目录）。
2. 双击 start-4p.bat。
3. 脚本会：
   - 关掉残留的 slot 进程；
   - 把 sdcard 模板复制成 instances\PC1 ~ PC4；
   - 每个实例写入自己的设备名 PC1~PC4；
   - 四个窗口排成 2×2：P1 左上、P2 右上、P3 左下、P4 右下。
   - 四个窗口无边框、2×2 紧贴，整体画面是屏幕左上角的 960×640（便于区域录制）；
     没有标题栏，关闭用 Alt+F4 或任务栏右键“关闭窗口”。


热键
----
四开运行期间，直接按 1 / 2 / 3 / 4 分别把 P1 / P2 / P3 / P4 窗口切到前台（最小化会自动还原）。
- 只在四开期间生效：四个窗口全部关闭后热键自动释放，平时不占用；
- 裸键全局占用，四开期间在别的程序里打字也会被它吃掉；游戏本身不用 1–4，不影响操作。

联机流程
--------
P1（主机）：
  1. 游戏中按 Right Shift + Tab 打开菜单，选「联机」；
  2. 顶部切到「4 人」（默认 2 人，按 X 或方向键切换）；
  3. 按 A 创建房间。

P2 / P3 / P4：
  1. 同样的菜单进「联机」；
  2. 选「加入联机」，按 A 加入；
  3. 进入房间页后按 A 准备。

主机：
  4. 四张卡都显示「已就绪」后，按 A 开始（长按 A 进入游戏）。

注意
----
- 每次 start-4p.bat 都会重铺 instances，等于四台都从同一起点冷启动。
  想保留存档就自己备份 instances\PC*\Saves。
- 退出联机：副机在房间页/联机状态页按 B（手柄 B / 键盘 X）→ 确认退出。
- 日志在 instances\PC*\linkSlot\Logs\linkSlot.log。

日志
----
- 一键收集：双击 `collect-logs.bat`，会在包目录生成
  `linkSlot-4p-logs-<时间>.zip`，里面含四台的：
  host_trace.log、linkSlot/Logs/*.log、设备名等配置。
  直接把 zip 发出来即可。
- 联机日志：instances\PC*\linkSlot\Logs\linkSlot.log（本包默认 debug 级别）
- 主机状态：instances\PC*\host_trace.log（每 2 秒一行：
  t / published / taken / pause / speed / room / client / cap / peers / ready / dib / src）

深度排查
--------
需要逐帧比对联机帧时，先在命令行设置环境变量再启动：

    set SLOT_LINK_PROBE=1
    start-4p.bat

开启后日志里会多出每帧的 `room: video sig=… state sig=…`（前 240 帧逐帧）。
默认关闭，不写这些行。

已知状态
--------
- 4 人联机：四台逐帧状态一致（1561 帧比对 0 差异）。
- 主机按一次 A 即开始房间并进入游戏，不需要按两次。
- 掌机端与本包共用同一套联机代码，修复同样生效（真机尚未实测）。

版本
----
v1.1.20 · 2026-12-01
