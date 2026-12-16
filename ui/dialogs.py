#!/usr/bin/env python
# -*- coding: utf-8 -*-
"""
@File         :dialogs.py
@Description  :主题化对话框 —— ttkbootstrap 弹窗的 tkinter 兼容层

原生的 tkinter.messagebox / tkinter.simpledialog 是 Tk 自带的经典弹窗，
不跟随 ttkbootstrap 主题，视觉上和主界面割裂（灰底、系统字体、老式按钮）。

这里用 ttkbootstrap 2.x 的 Messagebox / Querybox 包装出与 tkinter 相同的
调用签名（title, message, parent=...），调用点只需换 import，不用改调用。

ttkbootstrap 的 Messagebox 返回的是按钮文字（且可能被本地化），
yes/no 类方法在这里统一转换回 tkinter 的 True/False/None 语义。
"""
from ttkbootstrap.dialogs import Messagebox, Querybox


def _default_parent(parent):
    """没给 parent 时用主窗口，弹窗才会出现在主窗口所在的那块屏上。

    ttkbootstrap 在 parent=None 时按弹窗自身定位，结果会落到主屏；
    主窗口在副屏时弹窗就跑到另一块屏去了。
    """
    if parent is not None:
        return parent
    import tkinter
    return tkinter._default_root


class _Messagebox:
    """tkinter.messagebox 兼容层：签名统一为 (title, message, **kw)。"""

    @staticmethod
    def showinfo(title, message, **kw):
        Messagebox.show_info(str(message), str(title), parent=_default_parent(kw.get("parent")))
        return "ok"

    @staticmethod
    def showwarning(title, message, **kw):
        Messagebox.show_warning(str(message), str(title), parent=_default_parent(kw.get("parent")))
        return "ok"

    @staticmethod
    def showerror(title, message, **kw):
        Messagebox.show_error(str(message), str(title), parent=_default_parent(kw.get("parent")))
        return "ok"

    @staticmethod
    def askyesno(title, message, **kw):
        result = Messagebox.yesno(
            str(message), str(title), parent=_default_parent(kw.get("parent")),
            buttons=["否", "是"], localize=False)
        return result == "是"

    @staticmethod
    def askokcancel(title, message, **kw):
        result = Messagebox.okcancel(
            str(message), str(title), parent=_default_parent(kw.get("parent")),
            buttons=["取消", "确定"], localize=False)
        return result == "确定"

    @staticmethod
    def askyesnocancel(title, message, **kw):
        result = Messagebox.yesnocancel(
            str(message), str(title), parent=_default_parent(kw.get("parent")),
            buttons=["取消", "否", "是"], localize=False)
        if result == "是":
            return True
        if result == "否":
            return False
        return None


class _Simpledialog:
    """tkinter.simpledialog 兼容层（askstring / askinteger）。"""

    @staticmethod
    def askstring(title, prompt, initialvalue=None, parent=None, **kw):
        return Querybox.get_string(
            str(prompt), str(title), initialvalue=initialvalue,
            parent=_default_parent(parent))

    @staticmethod
    def askinteger(title, prompt, initialvalue=None, minvalue=None,
                   maxvalue=None, parent=None, **kw):
        return Querybox.get_integer(
            str(prompt), str(title), initialvalue=initialvalue,
            minvalue=minvalue, maxvalue=maxvalue,
            parent=_default_parent(parent))


messagebox = _Messagebox()
simpledialog = _Simpledialog()
