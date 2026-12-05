# 四开启动器共用的窗口工具。
#
# 背景（这是一个真实踩过的坑）：
#   1. winit 每个实例会创建两个顶层窗口——真正的游戏窗口（"Window Class"）
#      和一个 16x16 的 "Winit Thread Event Target" 辅助窗口。启动瞬间
#      `Process.MainWindowHandle` 可能先返回后者，于是标题/尺寸全设到了辅助
#      窗口上，真正的窗口保留默认标题和 480x320 客户区，看起来就是"四个窗口
#      启动大小不一样"。
#   2. `SetWindowPos` 的 cx/cy 是**外框**尺寸，而 `SLOT_WINDOW=480x320` 指定
#      的是**客户区**尺寸。直接按 480x320 设外框会让客户区变成 464x281。
# 所以这里按进程 id 找"最大的可见顶层窗口"，并把目标客户区尺寸加上边框再设外框。
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Diagnostics;

public static class SlotWin {
  public delegate bool EnumProc(IntPtr h, IntPtr l);

  [StructLayout(LayoutKind.Sequential)]
  public struct RECT { public int Left, Top, Right, Bottom; }

  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern bool SetWindowText(IntPtr h, string text);
  [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint flags);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int cmd);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc cb, IntPtr l);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] static extern bool GetClientRect(IntPtr h, out RECT r);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder sb, int max);
  [DllImport("user32.dll")] static extern int GetWindowLong(IntPtr h, int index);
  [DllImport("user32.dll")] static extern int SetWindowLong(IntPtr h, int index, int value);
  [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(IntPtr h, int attr, out RECT r, int size);
  [DllImport("user32.dll")] static extern bool IsIconic(IntPtr h);
  [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] static extern bool BringWindowToTop(IntPtr h);
  [DllImport("user32.dll")] static extern bool AttachThreadInput(uint attach, uint attachTo, bool on);
  [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId();
  [DllImport("user32.dll")] static extern void keybd_event(byte vk, byte scan, uint flags, IntPtr extra);
  [DllImport("user32.dll")] static extern void SwitchToThisWindow(IntPtr h, bool alt);

  // 进程最大的可见顶层窗口（跳过 winit 的 16x16 辅助窗口）；还没建好时返回 0。
  public static IntPtr GameWindow(uint pid) {
    IntPtr best = IntPtr.Zero;
    int bestArea = 0;
    EnumWindows((h, l) => {
      uint p;
      GetWindowThreadProcessId(h, out p);
      if (p != pid || !IsWindowVisible(h)) return true;
      StringBuilder cls = new StringBuilder(128);
      GetClassName(h, cls, 128);
      if (cls.ToString() == "Winit Thread Event Target") return true;
      RECT r;
      if (!GetWindowRect(h, out r)) return true;
      int area = (r.Right - r.Left) * (r.Bottom - r.Top);
      if (area > bestArea) { bestArea = area; best = h; }
      return true;
    }, IntPtr.Zero);
    return best;
  }

  // 边框占掉的宽/高（外框 - 客户区）。
  public static void FrameSize(IntPtr h, out int fw, out int fh) {
    fw = 0; fh = 0;
    RECT outer, client;
    if (!GetWindowRect(h, out outer) || !GetClientRect(h, out client)) return;
    fw = (outer.Right - outer.Left) - (client.Right - client.Left);
    fh = (outer.Bottom - outer.Top) - (client.Bottom - client.Top);
  }

  // 设标题，并把**客户区**调到 w x h，再挪到 (x, y)。
  // 去掉可调整大小的粗边框（保留标题栏）。带标题栏时四开至少要有标题那条缝，
  // 但左右边框可以细到 1 像素，横向几乎贴死。
  public static void Thin(IntPtr h) {
    if (h == IntPtr.Zero) return;
    int style = GetWindowLong(h, -16); // GWL_STYLE
    style &= ~(0x00040000 | 0x00010000 | 0x00020000); // THICKFRAME | MAXIMIZEBOX | MINIMIZEBOX
    SetWindowLong(h, -16, style);
  }

  // DWM 的可见外框（不含 Win10 给可缩放窗口留的隐形边）。
  public static void VisibleSize(IntPtr h, out int w, out int hgt, out int offL, out int offT) {
    w = 0; hgt = 0; offL = 0; offT = 0;
    RECT vis, win;
    if (DwmGetWindowAttribute(h, 9, out vis, Marshal.SizeOf(typeof(RECT))) != 0) return;
    if (!GetWindowRect(h, out win)) return;
    w = vis.Right - vis.Left;
    hgt = vis.Bottom - vis.Top;
    offL = vis.Left - win.Left;
    offT = vis.Top - win.Top;
  }

  // 按“可见外框”摆位：vx/vy 是可见左上角，客户区仍是 cw x ch。
  // 这样相邻窗口的可见边缘正好相接，不会有 7 像素的隐形边露成空隙。
  public static bool PlaceVisible(IntPtr h, string title, int vx, int vy, int cw, int ch) {
    if (h == IntPtr.Zero) return false;
    SetWindowText(h, title);
    RECT win, client;
    if (!GetWindowRect(h, out win) || !GetClientRect(h, out client)) return false;
    int frameW = (win.Right - win.Left) - (client.Right - client.Left);
    int frameH = (win.Bottom - win.Top) - (client.Bottom - client.Top);
    int vw, vh, offL, offT;
    VisibleSize(h, out vw, out vh, out offL, out offT);
    return SetWindowPos(h, IntPtr.Zero, vx - offL, vy - offT, cw + frameW, ch + frameH, 0x0064);
  }

  public static bool Place(IntPtr h, string title, int x, int y, int w, int hgt) {
    if (h == IntPtr.Zero) return false;
    SetWindowText(h, title);
    int fw, fh;
    FrameSize(h, out fw, out fh);
    // SWP_NOZORDER | SWP_FRAMECHANGED | SWP_SHOWWINDOW：Thin 改过样式后要重算边框。
    return SetWindowPos(h, IntPtr.Zero, x, y, w + fw, hgt + fh, 0x0064);
  }

  // 把窗口真正提到前台。
  //
  // 联机房间页开着的时候，单纯 SetForegroundWindow 会被前台锁挡住：它返回
  // true，但前台窗口其实没变（甚至变成无前台）。这里附加上目标线程和当前
  // 前台线程的输入队列，并模拟一次 Alt 键（Windows 认可的用户输入），再用
  // SwitchToThisWindow 兜底。
  public static bool Activate(IntPtr h) {
    if (h == IntPtr.Zero) return false;
    if (IsIconic(h)) ShowWindow(h, 9); // SW_RESTORE
    IntPtr fg = GetForegroundWindow();
    uint fgPid;
    uint fgThread = GetWindowThreadProcessId(fg, out fgPid);
    uint targetPid;
    uint targetThread = GetWindowThreadProcessId(h, out targetPid);
    uint me = GetCurrentThreadId();
    bool attachedTarget = targetThread != 0 && AttachThreadInput(me, targetThread, true);
    bool attachedFg = fgThread != 0 && fgThread != targetThread && AttachThreadInput(me, fgThread, true);
    BringWindowToTop(h);
    keybd_event(0x12, 0, 0, IntPtr.Zero); // Alt down
    bool ok = SetForegroundWindow(h);
    keybd_event(0x12, 0, 2, IntPtr.Zero); // Alt up
    if (attachedFg) AttachThreadInput(me, fgThread, false);
    if (attachedTarget) AttachThreadInput(me, targetThread, false);
    if (!ok || GetForegroundWindow() != h) {
      SwitchToThisWindow(h, true);
      ok = GetForegroundWindow() == h;
    }
    return ok;
  }
}

// 四开期间把裸键 1..4 注册成全局热键，按下去把对应窗口提到前台。
//
// 生命周期 = 四个实例的生命：Run 在四个进程都退出后自己结束并注销热键，所以
// 不启动四开时这几个键不会被占用。热键由隐藏的 SlotHotkeys.ps1 持有。
public static class SlotHotkeys {
  [StructLayout(LayoutKind.Sequential)]
  public struct MSG {
    public IntPtr hwnd;
    public uint message;
    public IntPtr wParam;
    public IntPtr lParam;
    public uint time;
    public int ptX;
    public int ptY;
  }

  [DllImport("user32.dll")] static extern bool RegisterHotKey(IntPtr hWnd, int id, uint mods, uint vk);
  [DllImport("user32.dll")] static extern bool UnregisterHotKey(IntPtr hWnd, int id);
  [DllImport("user32.dll")] static extern int GetMessage(out MSG msg, IntPtr hWnd, uint min, uint max);
  [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] static extern bool ShowWindow(IntPtr h, int cmd);
  [DllImport("user32.dll")] static extern bool IsIconic(IntPtr h);
  [DllImport("user32.dll")] static extern bool PostThreadMessage(uint id, uint msg, IntPtr w, IntPtr l);
  [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId();

  const uint WM_HOTKEY = 0x0312;
  const uint WM_QUIT = 0x0012;
  const uint MOD_NOREPEAT = 0x4000;

  // pids: P1..P4 的进程 id。返回 0 = 正常结束；1 = 一个热键都没注册上。
  public static int Run(int[] pids) {
    if (pids == null) return 1;
    int count = pids.Length < 4 ? pids.Length : 4;
    int registered = 0;
    for (int i = 0; i < count; i++) {
      if (!RegisterHotKey(IntPtr.Zero, i + 1, MOD_NOREPEAT, (uint)(0x31 + i))) break;
      registered++;
    }
    if (registered == 0) return 1;

    uint tid = GetCurrentThreadId();
    Thread watcher = new Thread(() => {
      while (true) {
        Thread.Sleep(1000);
        bool alive = false;
        for (int i = 0; i < count; i++) {
          try {
            Process.GetProcessById(pids[i]);
            alive = true;
          } catch {
            // 这个实例已经退出
          }
          if (alive) break;
        }
        if (!alive) {
          PostThreadMessage(tid, WM_QUIT, IntPtr.Zero, IntPtr.Zero);
          return;
        }
      }
    });
    watcher.IsBackground = true;
    watcher.Start();

    MSG msg;
    while (GetMessage(out msg, IntPtr.Zero, 0, 0) > 0) {
      if (msg.message != WM_HOTKEY) continue;
      int id = (int)msg.wParam;
      if (id < 1 || id > registered) continue;
      IntPtr h = SlotWin.GameWindow((uint)pids[id - 1]);
      if (h == IntPtr.Zero) continue;
      SlotWin.Activate(h);
    }
    for (int i = 0; i < registered; i++) UnregisterHotKey(IntPtr.Zero, i + 1);
    return 0;
  }
}
'@
