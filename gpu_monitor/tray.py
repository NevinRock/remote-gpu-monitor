"""Pure-stdlib Win32 system tray icon via Shell_NotifyIconW."""

from __future__ import annotations

import ctypes
import sys
import threading
from ctypes import wintypes
from pathlib import Path
from typing import Callable

if sys.platform == "win32":
    user32 = ctypes.WinDLL("user32", use_last_error=True)
    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
    shell32 = ctypes.WinDLL("shell32", use_last_error=True)

    LRESULT = ctypes.c_ssize_t
    WPARAM = ctypes.c_size_t
    LPARAM = ctypes.c_ssize_t
    WNDPROC = ctypes.WINFUNCTYPE(LRESULT, wintypes.HWND, wintypes.UINT, WPARAM, LPARAM)

    WM_DESTROY = 0x0002
    WM_CLOSE = 0x0010
    WM_COMMAND = 0x0111
    WM_USER = 0x0400
    WM_TRAY = WM_USER + 20
    WM_APP_UPDATE_TIP = WM_USER + 21
    WM_APP_UPDATE_ICON = WM_USER + 22
    WM_LBUTTONUP = 0x0202
    WM_RBUTTONUP = 0x0205
    WM_CONTEXTMENU = 0x007B

    NIM_ADD = 0x00000000
    NIM_MODIFY = 0x00000001
    NIM_DELETE = 0x00000002
    NIF_MESSAGE = 0x00000001
    NIF_ICON = 0x00000002
    NIF_TIP = 0x00000004

    IMAGE_ICON = 1
    LR_LOADFROMFILE = 0x00000010
    LR_DEFAULTSIZE = 0x00000040

    MF_STRING = 0x00000000
    MF_GRAYED = 0x00000001
    MF_CHECKED = 0x00000008
    MF_SEPARATOR = 0x00000800

    TPM_RIGHTBUTTON = 0x0002
    TPM_BOTTOMALIGN = 0x0020
    TPM_LEFTALIGN = 0x0000
    TPM_RETURNCMD = 0x0100

    SPI_GETWORKAREA = 0x0030
    ERROR_ALREADY_EXISTS = 183

    class GUID(ctypes.Structure):
        _fields_ = [
            ("Data1", wintypes.DWORD),
            ("Data2", wintypes.WORD),
            ("Data3", wintypes.WORD),
            ("Data4", ctypes.c_ubyte * 8),
        ]

    class WNDCLASSEXW(ctypes.Structure):
        _fields_ = [
            ("cbSize", wintypes.UINT),
            ("style", wintypes.UINT),
            ("lpfnWndProc", WNDPROC),
            ("cbClsExtra", ctypes.c_int),
            ("cbWndExtra", ctypes.c_int),
            ("hInstance", wintypes.HINSTANCE),
            ("hIcon", wintypes.HICON),
            ("hCursor", wintypes.HANDLE),
            ("hbrBackground", wintypes.HBRUSH),
            ("lpszMenuName", wintypes.LPCWSTR),
            ("lpszClassName", wintypes.LPCWSTR),
            ("hIconSm", wintypes.HICON),
        ]

    class NOTIFYICONDATAW(ctypes.Structure):
        _fields_ = [
            ("cbSize", wintypes.DWORD),
            ("hWnd", wintypes.HWND),
            ("uID", wintypes.UINT),
            ("uFlags", wintypes.UINT),
            ("uCallbackMessage", wintypes.UINT),
            ("hIcon", wintypes.HICON),
            ("szTip", wintypes.WCHAR * 128),
            ("dwState", wintypes.DWORD),
            ("dwStateMask", wintypes.DWORD),
            ("szInfo", wintypes.WCHAR * 256),
            ("uTimeoutOrVersion", wintypes.UINT),
            ("szInfoTitle", wintypes.WCHAR * 64),
            ("dwInfoFlags", wintypes.DWORD),
            ("guidItem", GUID),
            ("hBalloonIcon", wintypes.HICON),
        ]

    kernel32.GetModuleHandleW.argtypes = [wintypes.LPCWSTR]
    kernel32.GetModuleHandleW.restype = wintypes.HMODULE
    kernel32.CreateMutexW.argtypes = [ctypes.c_void_p, wintypes.BOOL, wintypes.LPCWSTR]
    kernel32.CreateMutexW.restype = wintypes.HANDLE
    kernel32.CloseHandle.argtypes = [wintypes.HANDLE]
    kernel32.CloseHandle.restype = wintypes.BOOL

    user32.RegisterClassExW.argtypes = [ctypes.POINTER(WNDCLASSEXW)]
    user32.RegisterClassExW.restype = wintypes.ATOM
    user32.UnregisterClassW.argtypes = [wintypes.LPCWSTR, wintypes.HINSTANCE]
    user32.UnregisterClassW.restype = wintypes.BOOL
    user32.CreateWindowExW.argtypes = [
        wintypes.DWORD,
        wintypes.LPCWSTR,
        wintypes.LPCWSTR,
        wintypes.DWORD,
        ctypes.c_int,
        ctypes.c_int,
        ctypes.c_int,
        ctypes.c_int,
        wintypes.HWND,
        wintypes.HMENU,
        wintypes.HINSTANCE,
        ctypes.c_void_p,
    ]
    user32.CreateWindowExW.restype = wintypes.HWND
    user32.DestroyWindow.argtypes = [wintypes.HWND]
    user32.DestroyWindow.restype = wintypes.BOOL
    user32.DefWindowProcW.argtypes = [wintypes.HWND, wintypes.UINT, WPARAM, LPARAM]
    user32.DefWindowProcW.restype = LRESULT
    user32.PostMessageW.argtypes = [wintypes.HWND, wintypes.UINT, WPARAM, LPARAM]
    user32.PostMessageW.restype = wintypes.BOOL
    user32.PostQuitMessage.argtypes = [ctypes.c_int]
    user32.PostQuitMessage.restype = None
    user32.GetMessageW.argtypes = [ctypes.POINTER(wintypes.MSG), wintypes.HWND, wintypes.UINT, wintypes.UINT]
    user32.GetMessageW.restype = wintypes.BOOL
    user32.TranslateMessage.argtypes = [ctypes.POINTER(wintypes.MSG)]
    user32.TranslateMessage.restype = wintypes.BOOL
    user32.DispatchMessageW.argtypes = [ctypes.POINTER(wintypes.MSG)]
    user32.DispatchMessageW.restype = LRESULT
    user32.RegisterWindowMessageW.argtypes = [wintypes.LPCWSTR]
    user32.RegisterWindowMessageW.restype = wintypes.UINT
    user32.LoadImageW.argtypes = [wintypes.HINSTANCE, wintypes.LPCWSTR, wintypes.UINT, ctypes.c_int, ctypes.c_int, wintypes.UINT]
    user32.LoadImageW.restype = wintypes.HANDLE
    user32.DestroyIcon.argtypes = [wintypes.HICON]
    user32.DestroyIcon.restype = wintypes.BOOL
    user32.CreatePopupMenu.argtypes = []
    user32.CreatePopupMenu.restype = wintypes.HMENU
    user32.DestroyMenu.argtypes = [wintypes.HMENU]
    user32.DestroyMenu.restype = wintypes.BOOL
    user32.AppendMenuW.argtypes = [wintypes.HMENU, wintypes.UINT, ctypes.c_size_t, wintypes.LPCWSTR]
    user32.AppendMenuW.restype = wintypes.BOOL
    user32.TrackPopupMenu.argtypes = [wintypes.HMENU, wintypes.UINT, ctypes.c_int, ctypes.c_int, ctypes.c_int, wintypes.HWND, ctypes.c_void_p]
    user32.TrackPopupMenu.restype = wintypes.BOOL
    user32.SetForegroundWindow.argtypes = [wintypes.HWND]
    user32.SetForegroundWindow.restype = wintypes.BOOL
    user32.GetCursorPos.argtypes = [ctypes.POINTER(wintypes.POINT)]
    user32.GetCursorPos.restype = wintypes.BOOL
    user32.SystemParametersInfoW.argtypes = [wintypes.UINT, wintypes.UINT, ctypes.c_void_p, wintypes.UINT]
    user32.SystemParametersInfoW.restype = wintypes.BOOL

    shell32.Shell_NotifyIconW.argtypes = [wintypes.DWORD, ctypes.POINTER(NOTIFYICONDATAW)]
    shell32.Shell_NotifyIconW.restype = wintypes.BOOL


def get_work_area() -> tuple[int, int, int, int]:
    """Return (left, top, right, bottom) of the primary monitor work area."""
    if sys.platform != "win32":
        return (0, 0, 1920, 1040)
    rect = wintypes.RECT()
    if user32.SystemParametersInfoW(SPI_GETWORKAREA, 0, ctypes.byref(rect), 0):
        return (rect.left, rect.top, rect.right, rect.bottom)
    return (0, 0, 1920, 1040)


def get_cursor_pos() -> tuple[int, int]:
    if sys.platform != "win32":
        return (0, 0)
    pt = wintypes.POINT()
    if user32.GetCursorPos(ctypes.byref(pt)):
        return (pt.x, pt.y)
    return (0, 0)


class SingleInstanceLock:
    """Named Windows mutex preventing duplicate tray icons."""

    def __init__(self, name: str = r"Local\RemoteGpuMonitorWindows") -> None:
        self._name = name
        self._handle: int | None = None

    def acquire(self) -> bool:
        if sys.platform != "win32":
            return True
        ctypes.set_last_error(0)
        handle = kernel32.CreateMutexW(None, False, self._name)
        if not handle:
            return True
        err = ctypes.get_last_error()
        if err == ERROR_ALREADY_EXISTS:
            kernel32.CloseHandle(handle)
            return False
        self._handle = handle
        return True

    def release(self) -> None:
        if sys.platform == "win32" and self._handle:
            kernel32.CloseHandle(self._handle)
            self._handle = None


class MenuItem:
    def __init__(
        self,
        label: str | None = None,
        callback: Callable[[], None] | None = None,
        *,
        separator: bool = False,
        enabled: bool = True,
        checked: bool = False,
    ) -> None:
        self.label = label or ""
        self.callback = callback
        self.separator = separator
        self.enabled = enabled
        self.checked = checked


class TrayIcon:
    """Runs a hidden Win32 message window owning a system tray icon."""

    def __init__(
        self,
        icon_path: Path,
        tooltip: str,
        on_left_click: Callable[[int, int], None],
        menu_builder: Callable[[], list[MenuItem]],
    ) -> None:
        self._icon_path = icon_path
        self._tooltip = tooltip[:127]
        self._on_left_click = on_left_click
        self._menu_builder = menu_builder

        self._lock = threading.Lock()
        self._thread: threading.Thread | None = None
        self._ready = threading.Event()
        self._hwnd: int | None = None
        self._hicon: int | None = None
        self._class_name = f"RemoteGpuMonitorTray_{id(self)}"
        self._taskbar_created_msg = 0
        self._wndproc_ref = None
        self._started_ok = False

    def start(self, timeout: float = 3.0) -> bool:
        if sys.platform != "win32":
            return False
        self._thread = threading.Thread(target=self._run, name="win32-tray", daemon=True)
        self._thread.start()
        self._ready.wait(timeout=timeout)
        return self._started_ok

    def stop(self) -> None:
        hwnd = self._hwnd
        if hwnd and sys.platform == "win32":
            user32.PostMessageW(hwnd, WM_CLOSE, 0, 0)
        if self._thread is not None:
            self._thread.join(timeout=2.0)
            self._thread = None

    def set_tooltip(self, tooltip: str) -> None:
        with self._lock:
            self._tooltip = tooltip[:127]
        hwnd = self._hwnd
        if hwnd and sys.platform == "win32":
            user32.PostMessageW(hwnd, WM_APP_UPDATE_TIP, 0, 0)

    def set_icon(self, icon_path: Path) -> None:
        with self._lock:
            self._icon_path = icon_path
        hwnd = self._hwnd
        if hwnd and sys.platform == "win32":
            user32.PostMessageW(hwnd, WM_APP_UPDATE_ICON, 0, 0)

    def _load_icon(self) -> int | None:
        with self._lock:
            path = str(self._icon_path)
        hicon = user32.LoadImageW(
            None,
            path,
            IMAGE_ICON,
            0,
            0,
            LR_LOADFROMFILE | LR_DEFAULTSIZE,
        )
        return hicon or None

    def _nid(self, hwnd: int, flags: int) -> "NOTIFYICONDATAW":
        nid = NOTIFYICONDATAW()
        nid.cbSize = ctypes.sizeof(NOTIFYICONDATAW)
        nid.hWnd = hwnd
        nid.uID = 1
        nid.uFlags = flags
        nid.uCallbackMessage = WM_TRAY
        if flags & NIF_ICON and self._hicon:
            nid.hIcon = self._hicon
        if flags & NIF_TIP:
            with self._lock:
                nid.szTip = self._tooltip[:127]
        return nid

    def _add_icon(self, hwnd: int) -> None:
        nid = self._nid(hwnd, NIF_MESSAGE | NIF_ICON | NIF_TIP)
        shell32.Shell_NotifyIconW(NIM_ADD, ctypes.byref(nid))

    def _modify_tip(self, hwnd: int) -> None:
        nid = self._nid(hwnd, NIF_TIP)
        shell32.Shell_NotifyIconW(NIM_MODIFY, ctypes.byref(nid))

    def _modify_icon(self, hwnd: int) -> None:
        new_icon = self._load_icon()
        if not new_icon:
            return
        old_icon = self._hicon
        self._hicon = new_icon
        nid = self._nid(hwnd, NIF_ICON)
        shell32.Shell_NotifyIconW(NIM_MODIFY, ctypes.byref(nid))
        if old_icon:
            user32.DestroyIcon(old_icon)

    def _remove_icon(self, hwnd: int) -> None:
        nid = self._nid(hwnd, 0)
        shell32.Shell_NotifyIconW(NIM_DELETE, ctypes.byref(nid))

    def _show_context_menu(self, hwnd: int) -> None:
        items = self._menu_builder()
        hmenu = user32.CreatePopupMenu()
        if not hmenu:
            return
        callbacks: dict[int, Callable[[], None]] = {}
        try:
            for idx, item in enumerate(items, start=1):
                if item.separator:
                    user32.AppendMenuW(hmenu, MF_SEPARATOR, 0, None)
                    continue
                flags = MF_STRING
                if not item.enabled:
                    flags |= MF_GRAYED
                if item.checked:
                    flags |= MF_CHECKED
                user32.AppendMenuW(hmenu, flags, idx, item.label)
                if item.callback is not None:
                    callbacks[idx] = item.callback

            x, y = get_cursor_pos()
            user32.SetForegroundWindow(hwnd)
            cmd = user32.TrackPopupMenu(
                hmenu,
                TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON | TPM_RETURNCMD,
                x,
                y,
                0,
                hwnd,
                None,
            )
            # Required by Win32 docs so the menu dismisses cleanly on subsequent clicks.
            user32.PostMessageW(hwnd, 0, 0, 0)
        finally:
            user32.DestroyMenu(hmenu)

        cb = callbacks.get(cmd)
        if cb is not None:
            cb()

    def _wndproc(self, hwnd: int, msg: int, wparam: int, lparam: int) -> int:
        if msg == WM_TRAY:
            event = lparam & 0xFFFF
            if event == WM_LBUTTONUP:
                x, y = get_cursor_pos()
                self._on_left_click(x, y)
                return 0
            if event in (WM_RBUTTONUP, WM_CONTEXTMENU):
                self._show_context_menu(hwnd)
                return 0
        elif msg == WM_APP_UPDATE_TIP:
            self._modify_tip(hwnd)
            return 0
        elif msg == WM_APP_UPDATE_ICON:
            self._modify_icon(hwnd)
            return 0
        elif self._taskbar_created_msg and msg == self._taskbar_created_msg:
            self._add_icon(hwnd)
            return 0
        elif msg == WM_CLOSE:
            self._remove_icon(hwnd)
            user32.DestroyWindow(hwnd)
            return 0
        elif msg == WM_DESTROY:
            if self._hicon:
                user32.DestroyIcon(self._hicon)
                self._hicon = None
            user32.PostQuitMessage(0)
            return 0
        return user32.DefWindowProcW(hwnd, msg, wparam, lparam)

    def _run(self) -> None:
        hinst = kernel32.GetModuleHandleW(None)
        self._taskbar_created_msg = user32.RegisterWindowMessageW("TaskbarCreated")
        self._wndproc_ref = WNDPROC(self._wndproc)

        wc = WNDCLASSEXW()
        wc.cbSize = ctypes.sizeof(WNDCLASSEXW)
        wc.lpfnWndProc = self._wndproc_ref
        wc.hInstance = hinst
        wc.lpszClassName = self._class_name
        atom = user32.RegisterClassExW(ctypes.byref(wc))
        if not atom:
            self._ready.set()
            return

        hwnd = user32.CreateWindowExW(
            0,
            self._class_name,
            "RemoteGpuMonitorTray",
            0,
            0,
            0,
            0,
            0,
            None,
            None,
            hinst,
            None,
        )
        if not hwnd:
            user32.UnregisterClassW(self._class_name, hinst)
            self._ready.set()
            return

        self._hwnd = hwnd
        self._hicon = self._load_icon()
        self._add_icon(hwnd)
        self._started_ok = True
        self._ready.set()

        msg = wintypes.MSG()
        while user32.GetMessageW(ctypes.byref(msg), None, 0, 0) > 0:
            user32.TranslateMessage(ctypes.byref(msg))
            user32.DispatchMessageW(ctypes.byref(msg))

        self._hwnd = None
        user32.UnregisterClassW(self._class_name, hinst)
