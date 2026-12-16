#!/usr/bin/env python
# -*- coding: utf-8 -*-
"""
界面层（ttkbootstrap），只调用 core，不直接做 IO。

这里的工具函数处理 Windows 与 Linux 间不对称的平台行为，
改之前先看注释。
"""
import os
import sys
import tkinter

from BusSpyTool import paths
from BusSpyTool.utils.logger import logger


# Tk uses "pixels per point"; 96 dpi (100% Windows scaling) is 96/72.
BASE_TK_SCALING = 96.0 / 72.0


def _clamp_scale(value: float) -> float:
    return max(0.75, min(3.0, float(value)))


def virtual_screen():
    """Windows virtual desktop rectangle (x, y, width, height), or None."""
    if sys.platform != "win32":
        return None
    try:
        import ctypes

        user32 = ctypes.windll.user32
        # SM_XVIRTUALSCREEN=76, SM_YVIRTUALSCREEN=77
        # SM_CXVIRTUALSCREEN=78, SM_CYVIRTUALSCREEN=79
        x = int(user32.GetSystemMetrics(76))
        y = int(user32.GetSystemMetrics(77))
        width = int(user32.GetSystemMetrics(78))
        height = int(user32.GetSystemMetrics(79))
        if width > 0 and height > 0:
            return x, y, width, height
    except Exception as error:
        logger.debug("读取虚拟桌面尺寸失败: %s", error)
    return None


def detect_ui_scale(x: int = None, y: int = None) -> float:
    """Best-effort Windows per-monitor scale at a screen point.

    Call this before creating the Tk root. If coordinates are omitted the
    cursor position is used, which is where a new window will usually open.
    On Linux, Xft.dpi / GDK_SCALE / QT_SCALE_FACTOR are used as a hint; Tk
    itself still owns the final scaling.
    """
    if sys.platform != "win32":
        # Linux desktops usually put the scale in X resources or a toolkit
        # environment variable. Tk itself reads Xft.dpi when the root is
        # created, so this is only needed to pick a matching window size and
        # to make the manual zoom start from the right value.
        if sys.platform.startswith("linux"):
            for key in ("GDK_SCALE", "QT_SCALE_FACTOR"):
                try:
                    value = os.environ.get(key)
                    if value:
                        return _clamp_scale(float(value))
                except (TypeError, ValueError):
                    pass
            try:
                import subprocess
                output = subprocess.check_output(
                    ["xrdb", "-query"], text=True, timeout=1.0,
                    stderr=subprocess.DEVNULL)
                for line in output.splitlines():
                    if line.lower().startswith("xft.dpi:"):
                        dpi = float(line.split(":", 1)[1].strip())
                        if dpi > 0:
                            return _clamp_scale(dpi / 96.0)
            except Exception:
                pass
        return 1.0
    try:
        import ctypes
        from ctypes import wintypes

        user32 = ctypes.windll.user32
        if x is None or y is None:
            point = wintypes.POINT()
            if not user32.GetCursorPos(ctypes.byref(point)):
                return 1.0
            x, y = point.x, point.y

        user32.MonitorFromPoint.argtypes = (wintypes.POINT, wintypes.DWORD)
        user32.MonitorFromPoint.restype = ctypes.c_void_p
        monitor = user32.MonitorFromPoint(
            wintypes.POINT(int(x), int(y)), 2)  # nearest monitor
        if monitor:
            try:
                shcore = ctypes.windll.shcore
                shcore.GetDpiForMonitor.argtypes = (
                    ctypes.c_void_p, ctypes.c_int,
                    ctypes.POINTER(ctypes.c_uint),
                    ctypes.POINTER(ctypes.c_uint))
                dpi_x = ctypes.c_uint()
                dpi_y = ctypes.c_uint()
                if shcore.GetDpiForMonitor(
                        monitor, 0, ctypes.byref(dpi_x),
                        ctypes.byref(dpi_y)) == 0 and dpi_x.value > 0:
                    return _clamp_scale(dpi_x.value / 96.0)
            except Exception:
                pass
        try:
            dpi = int(user32.GetDpiForSystem())
            if dpi > 0:
                return _clamp_scale(dpi / 96.0)
        except Exception:
            pass
    except Exception as error:
        logger.debug("检测界面缩放失败: %s", error)
    return 1.0


_MONITORINFO = None


def _monitor_info(handle):
    """Work area (x, y, width, height) of a monitor handle, or None."""
    global _MONITORINFO
    import ctypes
    from ctypes import wintypes

    if _MONITORINFO is None:
        class MONITORINFO(ctypes.Structure):
            _fields_ = (
                ("cbSize", wintypes.DWORD),
                ("rcMonitor", wintypes.RECT),
                ("rcWork", wintypes.RECT),
                ("dwFlags", wintypes.DWORD),
            )
        _MONITORINFO = MONITORINFO

    # argtypes 挂在共享的 windll.user32 上，谁先声明谁定型；这里每次都按同一
    # 个结构体重设，免得别处用别的结构体声明过后 byref 传不进去。
    user32 = ctypes.windll.user32
    user32.GetMonitorInfoW.argtypes = (
        ctypes.c_void_p, ctypes.POINTER(_MONITORINFO))
    info = _MONITORINFO()
    info.cbSize = ctypes.sizeof(_MONITORINFO)
    if not user32.GetMonitorInfoW(handle, ctypes.byref(info)):
        return None
    rect = info.rcWork
    return (rect.left, rect.top,
            rect.right - rect.left, rect.bottom - rect.top)


def monitor_work_area(x: int, y: int):
    """Windows work area (x, y, width, height) of the monitor at a point."""
    if sys.platform != "win32":
        return None
    try:
        import ctypes
        from ctypes import wintypes

        user32 = ctypes.windll.user32
        user32.MonitorFromPoint.argtypes = (wintypes.POINT, wintypes.DWORD)
        user32.MonitorFromPoint.restype = ctypes.c_void_p
        monitor = user32.MonitorFromPoint(
            wintypes.POINT(int(x), int(y)), 2)
        if not monitor:
            return None
        return _monitor_info(monitor)
    except Exception as error:
        logger.debug("读取显示器工作区失败: %s", error)
    return None


def monitor_work_areas():
    """所有显示器的工作区 [(x, y, width, height), ...]，非 Windows 返回空表。"""
    if sys.platform != "win32":
        return []
    try:
        import ctypes
        from ctypes import wintypes

        areas = []

        @ctypes.WINFUNCTYPE(wintypes.BOOL, ctypes.c_void_p, ctypes.c_void_p,
                            ctypes.POINTER(wintypes.RECT), ctypes.c_void_p)
        def _collect(handle, _hdc, _rect, _data):
            area = _monitor_info(handle)
            if area:
                areas.append(area)
            return True

        ctypes.windll.user32.EnumDisplayMonitors(None, None, _collect, 0)
        return areas
    except Exception as error:
        logger.debug("枚举显示器失败: %s", error)
    return []


def tk_scaling_for(scale: float) -> float:
    """Tk's scaling value (pixels per point) for a Windows scale factor."""
    return BASE_TK_SCALING * _clamp_scale(scale)


def current_ui_scale(window=None) -> float:
    """Return the scale currently applied to Tk, relative to 100%."""
    root = window or tkinter._default_root
    if root is None:
        return 1.0
    try:
        return float(root.tk.call("tk", "scaling")) / BASE_TK_SCALING
    except Exception:
        return 1.0


def ui_px(value: float, window=None) -> int:
    """Scale a hard-coded pixel dimension (Canvas line width, Tree column)."""
    return max(1, int(round(value * current_ui_scale(window))))


def set_physical_geometry(window, x: int, y: int, width: int, height: int):
    """Set the final Win32 window rectangle in physical pixels.

    Tk's geometry string can be re-scaled during a per-monitor DPI change, so
    the value we ask for is not always the rectangle that ends up on screen.
    Calling SetWindowPos after Tk has laid out removes that ambiguity.
    """
    try:
        window.geometry(f"{width}x{height}+{x}+{y}")
        window.update_idletasks()
    except Exception:
        return
    if sys.platform != "win32":
        return
    try:
        import ctypes
        from ctypes import wintypes

        user32 = ctypes.windll.user32
        handle = int(window.wm_frame(), 16)
        outer = wintypes.RECT()
        client = wintypes.RECT()
        user32.GetWindowRect(handle, ctypes.byref(outer))
        user32.GetClientRect(handle, ctypes.byref(client))
        dx = (outer.right - outer.left) - (client.right - client.left)
        dy = (outer.bottom - outer.top) - (client.bottom - client.top)
        user32.SetWindowPos(
            handle, 0, int(x), int(y),
            int(width) + dx, int(height) + dy, 0x0014)
    except Exception as error:
        logger.debug("设置窗口物理位置失败: %s", error)


def _scale_tree_columns(widget, ratio: float):
    """Scale existing Treeview columns after a zoom change."""
    try:
        import tkinter.ttk as ttk
    except Exception:
        return
    for child in widget.winfo_children():
        if isinstance(child, ttk.Treeview):
            columns = ["#0"] + list(child["columns"])
            for column in columns:
                try:
                    width = int(child.column(column, "width"))
                    child.column(column, width=max(20, int(round(width * ratio))))
                except Exception:
                    pass
        _scale_tree_columns(child, ratio)


def fit_tree_rowheight(window, extra_fonts=()):
    """Keep tree rows at least as tall as the fonts they actually render with.

    缩放切换后行高按比例缩小，但命名字体不一定跟着 tk scaling 重新渲染；
    行高小于字体高度时文字会被裁掉一半。
    """
    import tkinter.font as tkfont
    try:
        style = window.style
        fonts = [tkfont.nametofont("TkDefaultFont", root=window)]
        name = style.lookup("Treeview", "font")
        if name:
            fonts.append(tkfont.Font(root=window, font=name))
        fonts.extend(tkfont.Font(root=window, font=spec) for spec in extra_fonts)
        linespace = max(font.metrics("linespace") for font in fonts)
        wanted = linespace + 4
        current = style.lookup("Treeview", "rowheight")
        if not current or int(current) < wanted:
            style.configure("Treeview", rowheight=wanted)
    except Exception as error:
        logger.debug("调整树行高失败: %s", error)


def apply_ui_scale(window, scale: float):
    """Apply a new Tk scale at runtime.

    Tk does not rescale existing named fonts when ``tk scaling`` changes (the
    point size stays and the measured width does not move on X11), so the
    fonts are resized explicitly by the scale ratio.  ttkbootstrap's style is
    rebuilt afterwards and tree row heights are scaled as well.
    """
    old_scale = current_ui_scale(window) or 1.0
    ratio = scale / old_scale if old_scale > 0 else 1.0
    window.tk.call("tk", "scaling", tk_scaling_for(scale))
    # Windows/macOS re-render point-sized fonts when "tk scaling" changes.
    # X11/Tk does not, so only Linux needs the explicit font resize; doing it
    # on Windows would scale fonts twice (DPI + zoom) and crowd the widgets.
    if sys.platform.startswith("linux"):
        try:
            import tkinter.font as tkfont
            for name in tkfont.names(root=window):
                font = tkfont.nametofont(name, root=window)
                size = font.cget("size")
                if not size:
                    continue
                if size > 0:
                    new_size = max(6, int(round(size * ratio)))
                else:
                    new_size = -max(4, int(round(abs(size) * ratio)))
                if new_size != size:
                    font.configure(size=new_size)
        except Exception:
            pass
    try:
        style = window.style
        row_height = style.lookup("Treeview", "rowheight")
        if row_height:
            style.configure("Treeview",
                            rowheight=max(10, int(round(int(row_height) * ratio))))
        style.theme_use(style.theme.name)
    except Exception:
        pass
    _scale_tree_columns(window, ratio)
    fit_tree_rowheight(window)
    window.update_idletasks()


def set_app_user_model_id(app_id="busspy.BusSpyTool"):
    """给进程设置显式 AppUserModelID，否则 Windows 任务栏图标是空白的。

    任务栏按 AppUserModelID 分组并取图标，不认窗口的 wm_iconbitmap。不设的话
    Windows 会给宿主进程编一个隐式 ID，onedir 形态下取不到图标资源就显示空白方块。
    必须在建第一个窗口之前调用。
    """
    if sys.platform != "win32":
        return
    try:
        import ctypes

        ctypes.windll.shell32.SetCurrentProcessExplicitAppUserModelID(app_id)
    except Exception as error:
        logger.debug("设置 AppUserModelID 失败（不影响使用）: %s", error)


def apply_window_icon(window):
    """给窗口设置程序图标。Tk 里每个 Toplevel 有独立图标，要逐个设。

    Windows 上要设两次：tkinter 的 wm_iconbitmap 只要给了 default 就会忽略
    位置参数，而 -default 只管「后续新建且没有自己图标」的窗口，不刷新本窗口
    标题栏。-default 只在根窗口上设，给 Toplevel 设会改掉全局默认图标。

    X11 上 Tk 的 iconbitmap 不认 .ico（要 XBM 格式），Ubuntu 上会静默失败，
    所以 Linux 走 iconphoto + PhotoImage(PNG)。
    """
    try:
        if sys.platform == "win32":
            icon = paths.icon_file()
            if os.path.isfile(icon):
                if isinstance(window, tkinter.Tk):
                    window.wm_iconbitmap(default=icon)
                window.wm_iconbitmap(icon)
            return
        png = paths.icon_png_file()
        if not os.path.isfile(png):
            return
        image = tkinter.PhotoImage(master=window, file=png)
        window.iconphoto(True, image)
        # PhotoImage 被回收后图标会掉，必须挂在窗口上留引用
        window._app_icon_image = image
    except Exception as error:
        logger.debug("设置窗口图标失败（不影响使用）: %s", error)


def enable_per_monitor_dpi():
    """建窗口前设 per-monitor v2 DPI 感知。

    ttkbootstrap 默认把进程设成 system DPI aware，多显示器下副屏会被 DWM
    位图缩放（文字糊）、主屏又按系统缩放折算（偏小）。必须在创建 Tk 实例
    之前调用才有效。
    """
    if sys.platform != "win32":
        return
    try:
        import ctypes

        # -4 = DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2. It is a HANDLE,
        # not an int: without c_void_p the call silently fails on some builds.
        user32 = ctypes.windll.user32
        try:
            user32.SetProcessDpiAwarenessContext.argtypes = (ctypes.c_void_p,)
            user32.SetProcessDpiAwarenessContext.restype = ctypes.c_bool
            if user32.SetProcessDpiAwarenessContext(ctypes.c_void_p(-4)):
                return
        except Exception:
            pass
        try:
            ctypes.windll.shcore.SetProcessDpiAwareness(2)
        except Exception as error:
            logger.debug("设置 DPI 感知失败（不影响使用）: %s", error)
    except Exception as error:
        logger.debug("设置 DPI 感知失败（不影响使用）: %s", error)


def apply_titlebar_mode(window, dark: bool):
    """Windows 沉浸式深色标题栏。

    标题栏由 DWM 绘制，Tk 的主题管不到它 —— 不设的话深色主题下会留一条
    突兀的白边。属性号新版 20 / 旧版 19，两个都试。
    """
    if sys.platform != "win32":
        return
    try:
        import ctypes

        handle = ctypes.windll.user32.GetParent(window.winfo_id())
        value = ctypes.c_int(1 if dark else 0)
        for attribute in (20, 19):
            result = ctypes.windll.dwmapi.DwmSetWindowAttribute(
                handle, attribute, ctypes.byref(value), ctypes.sizeof(value))
            if result == 0:
                break
    except Exception as error:
        logger.debug("设置标题栏配色失败（不影响使用）: %s", error)


def style_menus(menu, colors):
    """给经典 Tk 下拉菜单手动配色。

    下拉菜单是经典 Tk 控件，不吃 ttk 主题，切深色主题后不配色会是白底黑字。
    """
    try:
        menu.configure(
            background=colors.bg, foreground=colors.fg,
            activebackground=colors.primary, activeforeground=colors.selectfg,
            selectcolor=colors.fg, borderwidth=0, relief="flat")
    except Exception as error:
        logger.debug("菜单配色失败（不影响使用）: %s", error)


def center_on_parent(window, parent=None, width=None, height=None):
    """把对话框放到父窗口所在的那块屏上，并保证整窗可见。

    Tk 的 winfo_screenwidth() 只报主屏，按它居中会让副屏上的弹窗跑到主屏去。
    这里按父窗口中心点找所在显示器的工作区，再把窗口夹进工作区内。
    """
    try:
        window.update_idletasks()
        if parent is None:
            parent = tkinter._default_root
        width = max(1, width or window.winfo_reqwidth())
        height = max(1, height or window.winfo_reqheight())
        fallback = (0, 0, window.winfo_screenwidth(),
                    window.winfo_screenheight())
        if parent is None:
            area = fallback
            center_x = area[0] + area[2] // 2
            center_y = area[1] + area[3] // 2
        else:
            center_x = parent.winfo_rootx() + parent.winfo_width() // 2
            center_y = parent.winfo_rooty() + parent.winfo_height() // 2
            area = monitor_work_area(center_x, center_y) or fallback
        ax, ay, aw, ah = area
        width = min(width, aw)
        height = min(height, ah)
        x = center_x - width // 2
        y = center_y - height // 2
        x = min(max(x, ax), max(ax, ax + aw - width))
        y = min(max(y, ay), max(ay, ay + ah - height))
        window.geometry(f"{width}x{height}+{x}+{y}")
    except Exception as error:
        logger.debug("对话框定位失败（不影响使用）: %s", error)


def show_centered(window, width=None, height=None):
    """先定位再显示，避免窗口从左上角闪到中心。

    不能用 ttkbootstrap 的 place_window_center()：它按 winfo_width() 算，
    withdraw 期间该值是 1，会偏半个窗口。这里用 reqwidth / 显式尺寸。
    """
    try:
        window.update_idletasks()
        width = width or window.winfo_reqwidth()
        height = height or window.winfo_reqheight()
        screen_w = window.winfo_screenwidth()
        screen_h = window.winfo_screenheight()
        x = max(0, (screen_w - width) // 2)
        y = max(0, (screen_h - height) // 3)
        window.geometry(f"{width}x{height}+{x}+{y}")
    except Exception as error:
        logger.debug("窗口居中失败（不影响使用）: %s", error)
    finally:
        # try/finally 保证搭界面出错时窗口也会显示，
        # 否则只剩一个看不见的进程
        window.deiconify()
