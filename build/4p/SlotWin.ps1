# 四开启动器共用的窗口工具。
#
# 背景（真实踩过的坑）：
#   1. winit 每个实例会创建两个顶层窗口——真正的游戏窗口（"Window Class"）
#      和一个 16x16 的 "Winit Thread Event Target" 辅助窗口。启动瞬间
#      `Process.MainWindowHandle` 可能先返回后者，于是标题/尺寸全设到了辅助
#      窗口上，真正的窗口保留默认标题和 480x320 客户区，看起来就是"四个窗口
#      启动大小不一样"。
#   2. `SetWindowPos` 的 cx/cy 是**外框**尺寸，而 `SLOT_WINDOW=480x320` 指定
#      的是**客户区**尺寸。直接按 480x320 设外框会让客户区变成 464x281。
#   3. Win10 的 `GetWindowRect` 比 DWM 可见外框大（左右下各有 7 像素隐形边），
#      按 rect 铺位会把这些隐形边算成窗口间的空隙；带标题栏时尤其明显。
# 所以这里按进程 id 找"最大的可见顶层窗口"，按客户区换算外框，并优先用
# DWM 的可见外框来铺位，让相邻窗口的可见边缘直接相接。
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Text;

public static class SlotWin {
  public delegate bool EnumProc(IntPtr h, IntPtr l);

  [StructLayout(LayoutKind.Sequential)]
  public struct RECT { public int Left, Top, Right, Bottom; }

  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern bool SetWindowText(IntPtr h, string text);
  [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint flags);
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

  // 去掉可调整大小的粗边框（保留标题栏），横向边框细到 1–2 像素。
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
}
'@
