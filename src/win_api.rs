use base64::Engine;
use std::collections::{HashMap, HashSet};
use std::ffi::{c_void, OsStr};
use std::net::Ipv4Addr;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use winreg::enums::*;
use winreg::RegKey;

pub(crate) const DPAPI_PREFIX: &str = "dpapi:";
const AUTOSTART_RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const AUTOSTART_REG_VALUE_NAME: &str = "VMwareRemoteAppStudio";

pub(crate) const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// 跨模块共享的底层 Win32 FFI 类型、消息常量与基础声明（由 `win_api`、`tray`、`tray_menu` 共用，消除重复声明）
pub(crate) mod ffi {
    use std::ffi::c_void;

    pub(crate) const WM_DESTROY: u32 = 0x0002;
    pub(crate) const WM_PAINT: u32 = 0x000F;
    pub(crate) const WM_CANCELMODE: u32 = 0x001F;
    pub(crate) const WM_TIMER: u32 = 0x0113;
    pub(crate) const WM_LBUTTONUP: u32 = 0x0202;
    pub(crate) const WM_RBUTTONUP: u32 = 0x0205;
    pub(crate) const WM_APP: u32 = 0x8000;
    pub(crate) const WM_TRAY_SHUTDOWN: u32 = WM_APP + 3;
    pub(crate) const WM_TRAY_FORCE_EXIT: u32 = WM_APP + 4;
    pub(crate) const WM_TRAY_REFRESH_ICON: u32 = WM_APP + 5;
    pub(crate) const WM_TRAY_SETTLE_HIDDEN: u32 = WM_APP + 6;
    pub(crate) const WM_TRAY_SHOW_MAIN: u32 = WM_APP + 7;

    pub(crate) const WS_POPUP: u32 = 0x8000_0000;
    pub(crate) const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
    pub(crate) const GWLP_USERDATA: i32 = -21;
    pub(crate) const SW_SHOW: i32 = 5;
    pub(crate) const DWMWA_BORDER_COLOR: u32 = 34;

    #[repr(C)]
    #[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
    pub(crate) struct PointW {
        pub x: i32,
        pub y: i32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
    pub(crate) struct RectW {
        pub left: i32,
        pub top: i32,
        pub right: i32,
        pub bottom: i32,
    }

    impl RectW {
        pub(crate) fn width(self) -> i32 {
            (self.right - self.left).max(0)
        }

        pub(crate) fn height(self) -> i32 {
            (self.bottom - self.top).max(0)
        }

        pub(crate) fn contains(self, x: i32, y: i32) -> bool {
            x >= self.left && x < self.right && y >= self.top && y < self.bottom
        }
    }

    #[repr(C)]
    pub(crate) struct WndClassExW {
        pub cb_size: u32,
        pub style: u32,
        pub lpfn_wnd_proc: Option<unsafe extern "system" fn(*mut c_void, u32, usize, isize) -> isize>,
        pub cb_cls_extra: i32,
        pub cb_wnd_extra: i32,
        pub h_instance: *mut c_void,
        pub h_icon: *mut c_void,
        pub h_cursor: *mut c_void,
        pub h_br_background: *mut c_void,
        pub lpsz_menu_name: *const u16,
        pub lpsz_class_name: *const u16,
        pub h_icon_sm: *mut c_void,
    }

    #[repr(C)]
    pub(crate) struct MsgW {
        pub hwnd: *mut c_void,
        pub message: u32,
        pub wparam: usize,
        pub lparam: isize,
        pub time: u32,
        pub pt: PointW,
    }

    #[link(name = "kernel32")]
    extern "system" {
        pub(crate) fn GetModuleHandleW(lp_module_name: *const u16) -> *mut c_void;
    }

    #[link(name = "dwmapi")]
    extern "system" {
        pub(crate) fn DwmSetWindowAttribute(
            hwnd: *mut c_void,
            dw_attribute: u32,
            pv_attribute: *const c_void,
            cb_attribute: u32,
        ) -> i32;
    }

    #[link(name = "gdi32")]
    extern "system" {
        pub(crate) fn CreateSolidBrush(color: u32) -> *mut c_void;
    }

    #[link(name = "user32")]
    extern "system" {
        pub(crate) fn RegisterClassExW(lpwcx: *const WndClassExW) -> u16;
        pub(crate) fn CreateWindowExW(
            dw_ex_style: u32,
            lp_class_name: *const u16,
            lp_window_name: *const u16,
            dw_style: u32,
            x: i32,
            y: i32,
            n_width: i32,
            n_height: i32,
            h_wnd_parent: *mut c_void,
            h_menu: *mut c_void,
            h_instance: *mut c_void,
            lp_param: *mut c_void,
        ) -> *mut c_void;
        pub(crate) fn DestroyWindow(hwnd: *mut c_void) -> i32;
        pub(crate) fn ShowWindow(hwnd: *mut c_void, cmd_show: i32) -> i32;
        pub(crate) fn DefWindowProcW(hwnd: *mut c_void, msg: u32, wparam: usize, lparam: isize) -> isize;
        pub(crate) fn GetMessageW(
            lp_msg: *mut MsgW,
            hwnd: *mut c_void,
            w_msg_filter_min: u32,
            w_msg_filter_max: u32,
        ) -> i32;
        pub(crate) fn TranslateMessage(lp_msg: *const MsgW) -> i32;
        pub(crate) fn DispatchMessageW(lp_msg: *const MsgW) -> isize;
        pub(crate) fn PostQuitMessage(n_exit_code: i32);
        pub(crate) fn GetClientRect(hwnd: *mut c_void, rect: *mut RectW) -> i32;
        pub(crate) fn GetDC(hwnd: *mut c_void) -> *mut c_void;
        pub(crate) fn ReleaseDC(hwnd: *mut c_void, hdc: *mut c_void) -> i32;
        pub(crate) fn FillRect(hdc: *mut c_void, rect: *const RectW, hbr: *mut c_void) -> i32;
        #[cfg(target_pointer_width = "64")]
        fn SetWindowLongPtrW(hwnd: *mut c_void, n_index: i32, dw_new_long: isize) -> isize;
        #[cfg(target_pointer_width = "64")]
        fn GetWindowLongPtrW(hwnd: *mut c_void, n_index: i32) -> isize;
        #[cfg(target_pointer_width = "32")]
        fn SetWindowLongW(hwnd: *mut c_void, n_index: i32, dw_new_long: i32) -> i32;
        #[cfg(target_pointer_width = "32")]
        fn GetWindowLongW(hwnd: *mut c_void, n_index: i32) -> i32;
    }

    pub(crate) unsafe fn set_window_user_data(hwnd: *mut c_void, data: isize) {
        #[cfg(target_pointer_width = "64")]
        {
            let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, data);
        }
        #[cfg(target_pointer_width = "32")]
        {
            let _ = SetWindowLongW(hwnd, GWLP_USERDATA, data as i32);
        }
    }

    pub(crate) unsafe fn get_window_user_data(hwnd: *mut c_void) -> isize {
        #[cfg(target_pointer_width = "64")]
        {
            GetWindowLongPtrW(hwnd, GWLP_USERDATA)
        }
        #[cfg(target_pointer_width = "32")]
        {
            GetWindowLongW(hwnd, GWLP_USERDATA) as isize
        }
    }

    pub(crate) unsafe fn dwm_set_attr<T>(hwnd: *mut c_void, attr: u32, val: &T) -> i32 {
        DwmSetWindowAttribute(
            hwnd,
            attr,
            val as *const T as *const c_void,
            std::mem::size_of::<T>() as u32,
        )
    }
}

use ffi::{
    dwm_set_attr, CreateSolidBrush, FillRect, GetClientRect, GetDC, RectW, ReleaseDC, ShowWindow,
    DWMWA_BORDER_COLOR, SW_SHOW,
};

const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x1;
const CRED_TYPE_GENERIC: u32 = 1;
const CRED_PERSIST_LOCAL_MACHINE: u32 = 2;
const ERROR_NOT_FOUND: u32 = 1168;
const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
const MOVEFILE_WRITE_THROUGH: u32 = 0x8;
const CP_ACP: u32 = 0;

// DWM / Win32 窗口防闪白与沉浸式暗黑标题栏属性
const DWMWA_CLOAK: u32 = 13;
const DWMWA_USE_IMMERSIVE_DARK_MODE_BEFORE_20H1: u32 = 19;
const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
const DWMWA_CAPTION_COLOR: u32 = 35;
const DWMWA_TEXT_COLOR: u32 = 36;
const CLOAK_WARMUP_FRAMES: u8 = 2;
const CLOAK_TIMEOUT_MS: u64 = 160;
const GCLP_HBRBACKGROUND: i32 = -10;
const ERROR_ALREADY_EXISTS: u32 = 183;
const SW_HIDE: i32 = 0;
const SW_RESTORE: i32 = 9;
const WM_CLOSE: u32 = 0x0010;
const THREAD_QUERY_LIMITED_INFORMATION: u32 = 0x0800;
const GENERIC_READ: u32 = 0x8000_0000;
const FILE_SHARE_READ: u32 = 0x0000_0001;
const OPEN_EXISTING: u32 = 3;
const FILE_ATTRIBUTE_NORMAL: u32 = 0x0000_0080;
const PAGE_READONLY: u32 = 0x02;
const FILE_MAP_READ: u32 = 0x0004;
const SEM_FAILCRITICALERRORS: u32 = 0x0001;
const SEM_NOGPFAULTERRORBOX: u32 = 0x0002;
const SEM_NOOPENFILEERRORBOX: u32 = 0x8000;
const MB_OK: u32 = 0x0000_0000;
const MB_ICONERROR: u32 = 0x0000_0010;
const MB_SETFOREGROUND: u32 = 0x0001_0000;

// COM IFileOpenDialog 常量（来自 Windows SDK ShObjIdl_core.h）
const COINIT_APARTMENTTHREADED: u32 = 0x2;
const COINIT_DISABLE_OLE1DDE: u32 = 0x4;
const CLSCTX_INPROC_SERVER: u32 = 0x1;
const RPC_E_CHANGED_MODE: i32 = 0x8001_0106u32 as i32;
const FOS_NOCHANGEDIR: u32 = 0x0000_0008;
const FOS_FORCEFILESYSTEM: u32 = 0x0000_0040;
const FOS_FILEMUSTEXIST: u32 = 0x0000_1000;
const SIGDN_FILESYSPATH: u32 = 0x8005_8000;

#[repr(C)]
struct DataBlob {
    cb_data: u32,
    pb_data: *mut u8,
}

#[repr(C)]
struct FileTime {
    dw_low_date_time: u32,
    dw_high_date_time: u32,
}

#[repr(C)]
struct CredentialW {
    flags: u32,
    cred_type: u32,
    target_name: *mut u16,
    comment: *mut u16,
    last_written: FileTime,
    credential_blob_size: u32,
    credential_blob: *mut u8,
    persist: u32,
    attribute_count: u32,
    attributes: *mut c_void,
    target_alias: *mut u16,
    user_name: *mut u16,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct Guid {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

#[repr(C)]
struct ComDlgFilterSpec {
    psz_name: *const u16,
    psz_spec: *const u16,
}

// {B4BFCC3A-DB2C-424C-B029-7FE99A87C641}
const FOLDERID_DESKTOP: Guid = Guid {
    data1: 0xB4BFCC3A,
    data2: 0xDB2C,
    data3: 0x424C,
    data4: [0xB0, 0x29, 0x7F, 0xE9, 0x9A, 0x87, 0xC6, 0x41],
};

// {DC1C5A9C-E88A-4DDE-A5A1-60F82A20AEF7}
const CLSID_FILE_OPEN_DIALOG: Guid = Guid {
    data1: 0xDC1C5A9C,
    data2: 0xE88A,
    data3: 0x4DDE,
    data4: [0xA5, 0xA1, 0x60, 0xF8, 0x2A, 0x20, 0xAE, 0xF7],
};

// {42F85136-DB7E-439C-85F1-E4075D135FC8}
const IID_IFILE_DIALOG: Guid = Guid {
    data1: 0x42F85136,
    data2: 0xDB7E,
    data3: 0x439C,
    data4: [0x85, 0xF1, 0xE4, 0x07, 0x5D, 0x13, 0x5F, 0xC8],
};

#[link(name = "crypt32")]
extern "system" {
    fn CryptProtectData(
        p_data_in: *const DataBlob,
        sz_data_descr: *const u16,
        p_optional_entropy: *const DataBlob,
        pv_reserved: *mut c_void,
        p_prompt_struct: *mut c_void,
        dw_flags: u32,
        p_data_out: *mut DataBlob,
    ) -> i32;

    fn CryptUnprotectData(
        p_data_in: *const DataBlob,
        ppsz_data_descr: *mut *mut u16,
        p_optional_entropy: *const DataBlob,
        pv_reserved: *mut c_void,
        p_prompt_struct: *mut c_void,
        dw_flags: u32,
        p_data_out: *mut DataBlob,
    ) -> i32;
}

#[link(name = "advapi32")]
extern "system" {
    fn CredWriteW(credential: *const CredentialW, flags: u32) -> i32;
    fn CredDeleteW(target_name: *const u16, cred_type: u32, flags: u32) -> i32;
}

#[link(name = "shell32")]
extern "system" {
    fn SHGetKnownFolderPath(
        rfid: *const Guid,
        dw_flags: u32,
        h_token: *mut c_void,
        ppsz_path: *mut *mut u16,
    ) -> i32;
    fn SetCurrentProcessExplicitAppUserModelID(app_id: *const u16) -> i32;
    fn ShellExecuteW(
        hwnd: isize,
        operation: *const u16,
        file: *const u16,
        parameters: *const u16,
        directory: *const u16,
        show_cmd: i32,
    ) -> isize;
}

#[link(name = "ole32")]
extern "system" {
    fn CoTaskMemFree(pv: *mut c_void);
    fn CoInitializeEx(pv_reserved: *mut c_void, dw_co_init: u32) -> i32;
    fn CoUninitialize();
    fn CoCreateInstance(
        rclsid: *const Guid,
        p_unk_outer: *mut c_void,
        dw_cls_context: u32,
        riid: *const Guid,
        ppv: *mut *mut c_void,
    ) -> i32;
}

#[repr(C)]
struct SystemTimeW {
    w_year: u16,
    w_month: u16,
    w_day_of_week: u16,
    w_day: u16,
    w_hour: u16,
    w_minute: u16,
    w_second: u16,
    w_milliseconds: u16,
}

#[link(name = "user32")]
extern "system" {
    #[cfg(target_pointer_width = "64")]
    fn SetClassLongPtrW(hwnd: *mut c_void, index: i32, new_long: isize) -> usize;
    #[cfg(target_pointer_width = "32")]
    fn SetClassLongW(hwnd: *mut c_void, index: i32, new_long: i32) -> u32;
    fn FindWindowW(class_name: *const u16, window_name: *const u16) -> *mut c_void;
    fn IsIconic(hwnd: *mut c_void) -> i32;
    fn IsWindowVisible(hwnd: *mut c_void) -> i32;
    fn BringWindowToTop(hwnd: *mut c_void) -> i32;
    fn SetForegroundWindow(hwnd: *mut c_void) -> i32;
    fn PostMessageW(hwnd: *mut c_void, msg: u32, wparam: usize, lparam: isize) -> i32;
    fn GetActiveWindow() -> *mut c_void;
    fn EnumWindows(
        enum_func: unsafe extern "system" fn(*mut c_void, isize) -> i32,
        lparam: isize,
    ) -> i32;
    fn GetWindowTextLengthW(hwnd: *mut c_void) -> i32;
    fn GetWindowTextW(hwnd: *mut c_void, lp_string: *mut u16, n_max_count: i32) -> i32;
    fn GetWindowThreadProcessId(hwnd: *mut c_void, lpdw_process_id: *mut u32) -> u32;
    fn ChangeWindowMessageFilterEx(
        hwnd: *mut c_void,
        message: u32,
        action: u32,
        p_change_filter_struct: *mut c_void,
    ) -> i32;
    fn MessageBoxW(
        hwnd: *mut c_void,
        lp_text: *const u16,
        lp_caption: *const u16,
        u_type: u32,
    ) -> i32;
}

#[link(name = "iphlpapi")]
extern "system" {
    fn GetExtendedTcpTable(
        p_tcp_table: *mut c_void,
        pdw_size: *mut u32,
        b_order: i32,
        ul_af: u32,
        table_class: u32,
        reserved: u32,
    ) -> u32;
}

#[repr(C)]
#[derive(Clone, Copy)]
struct MibTcpRowOwnerPid {
    dw_state: u32,
    dw_local_addr: u32,
    dw_local_port: u32,
    dw_remote_addr: u32,
    dw_remote_port: u32,
    dw_owning_pid: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ProcessEntry32W {
    dw_size: u32,
    cnt_usage: u32,
    th32_process_id: u32,
    th32_default_heap_id: usize,
    th32_module_id: u32,
    cnt_threads: u32,
    th32_parent_process_id: u32,
    pc_pri_class_base: i32,
    dw_flags: u32,
    sz_exe_file: [u16; 260],
}

#[link(name = "kernel32")]
extern "system" {
    fn LocalFree(h_mem: *mut c_void) -> *mut c_void;
    fn GetLastError() -> u32;
    fn SetErrorMode(u_mode: u32) -> u32;
    fn CreateToolhelp32Snapshot(dw_flags: u32, th32_process_id: u32) -> *mut c_void;
    fn Process32FirstW(h_snapshot: *mut c_void, lppe: *mut ProcessEntry32W) -> i32;
    fn Process32NextW(h_snapshot: *mut c_void, lppe: *mut ProcessEntry32W) -> i32;
    fn OpenProcess(dw_desired_access: u32, b_inherit_handle: i32, dw_process_id: u32) -> *mut c_void;
    fn TerminateProcess(h_process: *mut c_void, u_exit_code: u32) -> i32;
    fn WaitForSingleObject(h_handle: *mut c_void, dw_milliseconds: u32) -> u32;
    fn QueryFullProcessImageNameW(
        h_process: *mut c_void,
        dw_flags: u32,
        lp_exe_name: *mut u16,
        lpdw_size: *mut u32,
    ) -> i32;
    fn GetLocalTime(lp_system_time: *mut SystemTimeW);
    fn GetUserDefaultUILanguage() -> u16;
    fn MoveFileExW(existing_file_name: *const u16, new_file_name: *const u16, flags: u32) -> i32;
    fn CreateMutexW(
        lp_mutex_attributes: *mut c_void,
        b_initial_owner: i32,
        lp_name: *const u16,
    ) -> *mut c_void;
    fn ReleaseMutex(h_mutex: *mut c_void) -> i32;
    fn CloseHandle(h_object: *mut c_void) -> i32;
    fn CreateFileW(
        lp_file_name: *const u16,
        dw_desired_access: u32,
        dw_share_mode: u32,
        lp_security_attributes: *mut c_void,
        dw_creation_disposition: u32,
        dw_flags_and_attributes: u32,
        h_template_file: *mut c_void,
    ) -> *mut c_void;
    fn GetFileSizeEx(h_file: *mut c_void, lp_file_size: *mut i64) -> i32;
    fn CreateFileMappingW(
        h_file: *mut c_void,
        lp_file_mapping_attributes: *mut c_void,
        fl_protect: u32,
        dw_maximum_size_high: u32,
        dw_maximum_size_low: u32,
        lp_name: *const u16,
    ) -> *mut c_void;
    fn MapViewOfFile(
        h_file_mapping_object: *mut c_void,
        dw_desired_access: u32,
        dw_file_offset_high: u32,
        dw_file_offset_low: u32,
        dw_number_of_bytes_to_map: usize,
    ) -> *mut c_void;
    fn GetCurrentProcess() -> *mut c_void;
    fn GetCurrentThread() -> *mut c_void;
    fn DuplicateHandle(
        h_source_process_handle: *mut c_void,
        h_source_handle: *mut c_void,
        h_target_process_handle: *mut c_void,
        lp_target_handle: *mut *mut c_void,
        dw_desired_access: u32,
        b_inherit_handle: i32,
        dw_options: u32,
    ) -> i32;
    fn GetThreadTimes(
        h_thread: *mut c_void,
        lp_creation_time: *mut FileTime,
        lp_exit_time: *mut FileTime,
        lp_kernel_time: *mut FileTime,
        lp_user_time: *mut FileTime,
    ) -> i32;
    fn SetProcessWorkingSetSizeEx(
        h_process: *mut c_void,
        dw_minimum_working_set_size: usize,
        dw_maximum_working_set_size: usize,
        flags: u32,
    ) -> i32;
    fn MultiByteToWideChar(
        code_page: u32,
        dw_flags: u32,
        lp_multi_byte_str: *const u8,
        cb_multi_byte: i32,
        lp_wide_char_str: *mut u16,
        cch_wide_char: i32,
    ) -> i32;
}

pub(crate) fn to_wide_null(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

pub(crate) fn set_foreground_window_raw(hwnd: *mut c_void) {
    if !hwnd.is_null() {
        unsafe {
            let _ = SetForegroundWindow(hwnd);
        }
    }
}

pub(crate) fn post_message_raw(hwnd: *mut c_void, msg: u32, wparam: usize, lparam: isize) {
    if !hwnd.is_null() {
        unsafe {
            let _ = PostMessageW(hwnd, msg, wparam, lparam);
        }
    }
}

/// 极简 RAII 守卫：自动调用 `LocalFree` 释放 DPAPI 输出缓冲区
struct LocalMemGuard(*mut c_void);
impl Drop for LocalMemGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                LocalFree(self.0);
            }
        }
    }
}

/// 极简 RAII 守卫：自动调用 `CloseHandle` 释放 Win32 内核句柄
struct WinHandleGuard(*mut c_void);
impl Drop for WinHandleGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

/// 极简 RAII 守卫：自动调用 `CoTaskMemFree` 释放 Shell/COM 字符串
struct CoTaskMemGuard(*mut c_void);
impl Drop for CoTaskMemGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                CoTaskMemFree(self.0);
            }
        }
    }
}

/// 极简 RAII 守卫：在当前线程按需成对执行 `CoUninitialize`
struct ComInitGuard(bool);
impl Drop for ComInitGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

/// 极简 RAII 守卫：自动调用 COM `IUnknown::Release`（vtable 槽位 2）
struct ComPtr(*mut c_void);
impl ComPtr {
    unsafe fn vtbl(&self) -> *const *const c_void {
        *(self.0 as *const *const *const c_void)
    }
}
impl Drop for ComPtr {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let release: unsafe extern "system" fn(*mut c_void) -> u32 =
                    std::mem::transmute(*self.vtbl().add(2));
                let _ = release(self.0);
            }
        }
    }
}

/// 读取操作系统当前本地时分秒（兼容任意时区，无需硬编码 UTC 偏移）
pub fn get_local_hms() -> (u16, u16, u16) {
    let mut st = SystemTimeW {
        w_year: 0,
        w_month: 0,
        w_day_of_week: 0,
        w_day: 0,
        w_hour: 0,
        w_minute: 0,
        w_second: 0,
        w_milliseconds: 0,
    };
    unsafe {
        GetLocalTime(&mut st);
    }
    (st.w_hour, st.w_minute, st.w_second)
}

/// 抑制 Windows 致命系统弹窗（如子进程 `vmrun.exe` 缺失 `vix.dll` 时的模态报错框）；
/// 子进程会自动继承该错误模式，改为返回标准退出码（如 `0xC0000135`）供应用内给出清晰诊断。
pub fn suppress_critical_error_dialogs() {
    unsafe {
        let _ = SetErrorMode(
            SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX,
        );
    }
}

/// 弹出 Windows 原生错误提示框（用于无控制台 GUI 程序启动失败或严重崩溃时兜底提示，杜绝双击毫无反应）
pub fn show_error_message_box(title: &str, message: &str) {
    let title_w = to_wide_null(OsStr::new(title));
    let msg_w = to_wide_null(OsStr::new(message));
    unsafe {
        let _ = MessageBoxW(
            ptr::null_mut(),
            msg_w.as_ptr(),
            title_w.as_ptr(),
            MB_OK | MB_ICONERROR | MB_SETFOREGROUND,
        );
    }
}

/// 读取当前 Windows 用户的默认 UI 语言 ID（如 `0x0804` 中文、`0x0409` 英文）
pub fn get_user_default_ui_lang_id() -> u16 {
    unsafe { GetUserDefaultUILanguage() }
}

unsafe fn uncloak_hwnd(hwnd: *mut c_void) {
    let cloak_off: i32 = 0;
    let _ = dwm_set_attr(hwnd, DWMWA_CLOAK, &cloak_off);
}

fn wide_ptr_to_os_string(raw_ptr: *const u16) -> std::ffi::OsString {
    let mut len = 0usize;
    unsafe {
        while *raw_ptr.add(len) != 0 {
            len += 1;
        }
        std::ffi::OsString::from_wide(std::slice::from_raw_parts(raw_ptr, len))
    }
}

/// 构造 Windows IFileDialog 过滤器通配模式（如 `&["png", "jpg"]` -> `"*.png;*.jpg"`）
fn build_dialog_filter_pattern(extensions: &[&str]) -> String {
    let mut out = String::new();
    for ext in extensions {
        let clean = ext.trim().trim_start_matches('.').trim_start_matches("*.");
        if clean.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push(';');
        }
        out.push_str("*.");
        out.push_str(clean);
    }
    if out.is_empty() {
        "*.*".to_string()
    } else {
        out
    }
}

struct FileOpenDialogSession {
    dialog: ComPtr,
    _com: ComInitGuard,
}

fn create_configured_file_open_dialog(
    title: &str,
    filter_name: &str,
    extensions: &[&str],
) -> Option<FileOpenDialogSession> {
    unsafe {
        let init_hr = CoInitializeEx(
            ptr::null_mut(),
            COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE,
        );
        let com_guard = if init_hr >= 0 {
            ComInitGuard(true)
        } else if init_hr == RPC_E_CHANGED_MODE {
            ComInitGuard(false)
        } else {
            return None;
        };

        let mut raw_dialog: *mut c_void = ptr::null_mut();
        let hr = CoCreateInstance(
            &CLSID_FILE_OPEN_DIALOG,
            ptr::null_mut(),
            CLSCTX_INPROC_SERVER,
            &IID_IFILE_DIALOG,
            &mut raw_dialog,
        );
        if hr < 0 || raw_dialog.is_null() {
            return None;
        }
        let dialog = ComPtr(raw_dialog);
        let vtbl = dialog.vtbl();

        let title_w = to_wide_null(OsStr::new(title));
        let set_title: unsafe extern "system" fn(*mut c_void, *const u16) -> i32 =
            std::mem::transmute(*vtbl.add(17));
        let _ = set_title(dialog.0, title_w.as_ptr());

        if !filter_name.is_empty() && !extensions.is_empty() {
            let name_w = to_wide_null(OsStr::new(filter_name));
            let spec_pattern = build_dialog_filter_pattern(extensions);
            let spec_w = to_wide_null(OsStr::new(&spec_pattern));
            let filter_spec = ComDlgFilterSpec {
                psz_name: name_w.as_ptr(),
                psz_spec: spec_w.as_ptr(),
            };
            let set_file_types: unsafe extern "system" fn(
                *mut c_void,
                u32,
                *const ComDlgFilterSpec,
            ) -> i32 = std::mem::transmute(*vtbl.add(4));
            let _ = set_file_types(dialog.0, 1, &filter_spec);
        }

        let get_options: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32 =
            std::mem::transmute(*vtbl.add(10));
        let set_options: unsafe extern "system" fn(*mut c_void, u32) -> i32 =
            std::mem::transmute(*vtbl.add(9));
        let mut opts: u32 = 0;
        if get_options(dialog.0, &mut opts) >= 0 {
            let _ = set_options(
                dialog.0,
                opts | FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST | FOS_NOCHANGEDIR,
            );
        }

        Some(FileOpenDialogSession {
            dialog,
            _com: com_guard,
        })
    }
}

/// 通过原生 Windows COM `IFileOpenDialog` 弹出单文件选择框（现代 Vista+ 外观，零额外 crate 依赖）
pub fn pick_file_dialog(title: &str, filter_name: &str, extensions: &[&str]) -> Option<PathBuf> {
    let session = create_configured_file_open_dialog(title, filter_name, extensions)?;
    let dialog = &session.dialog;
    unsafe {
        let vtbl = dialog.vtbl();
        let owner = GetActiveWindow();
        let show: unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32 =
            std::mem::transmute(*vtbl.add(3));
        if show(dialog.0, owner) < 0 {
            return None;
        }

        let get_result: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32 =
            std::mem::transmute(*vtbl.add(20));
        let mut raw_item: *mut c_void = ptr::null_mut();
        if get_result(dialog.0, &mut raw_item) < 0 || raw_item.is_null() {
            return None;
        }
        let item = ComPtr(raw_item);
        let item_vtbl = item.vtbl();
        let get_display_name: unsafe extern "system" fn(*mut c_void, u32, *mut *mut u16) -> i32 =
            std::mem::transmute(*item_vtbl.add(5));
        let mut psz_path: *mut u16 = ptr::null_mut();
        if get_display_name(item.0, SIGDN_FILESYSPATH, &mut psz_path) < 0 || psz_path.is_null() {
            return None;
        }
        let _mem = CoTaskMemGuard(psz_path as *mut c_void);
        Some(PathBuf::from(wide_ptr_to_os_string(psz_path)))
    }
}

/// 使用 Windows DPAPI（绑定当前系统用户）加密敏感凭据
pub fn protect_secret(plain: &str) -> Result<String, String> {
    if plain.is_empty() {
        return Ok(String::new());
    }
    let bytes = plain.as_bytes();
    let in_blob = DataBlob {
        cb_data: bytes.len() as u32,
        pb_data: bytes.as_ptr() as *mut u8,
    };
    let mut out_blob = DataBlob {
        cb_data: 0,
        pb_data: ptr::null_mut(),
    };
    let ok = unsafe {
        CryptProtectData(
            &in_blob,
            ptr::null(),
            ptr::null(),
            ptr::null_mut(),
            ptr::null_mut(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    };
    if ok == 0 || out_blob.pb_data.is_null() {
        let code = unsafe { GetLastError() };
        return Err(format!("DPAPI 加密失败 (错误码 {})", code));
    }
    let _guard = LocalMemGuard(out_blob.pb_data as *mut c_void);
    let slice = unsafe { std::slice::from_raw_parts(out_blob.pb_data, out_blob.cb_data as usize) };
    let encoded = base64::engine::general_purpose::STANDARD.encode(slice);
    Ok(format!("{}{}", DPAPI_PREFIX, encoded))
}

/// 解密 Windows DPAPI 密文（强制要求 `dpapi:` 前缀，杜绝损坏数据被静默视为明文）
pub fn unprotect_secret(stored: &str) -> Result<String, String> {
    if stored.is_empty() {
        return Ok(String::new());
    }
    let Some(b64) = stored.strip_prefix(DPAPI_PREFIX) else {
        return Err("无效的密码密文格式（缺少 dpapi: 前缀）".into());
    };
    let cipher = base64::engine::general_purpose::STANDARD
        .decode(b64)
        .map_err(|e| format!("密码密文 Base64 损坏: {}", e))?;
    if cipher.is_empty() {
        return Ok(String::new());
    }
    let in_blob = DataBlob {
        cb_data: cipher.len() as u32,
        pb_data: cipher.as_ptr() as *mut u8,
    };
    let mut out_blob = DataBlob {
        cb_data: 0,
        pb_data: ptr::null_mut(),
    };
    let ok = unsafe {
        CryptUnprotectData(
            &in_blob,
            ptr::null_mut(),
            ptr::null(),
            ptr::null_mut(),
            ptr::null_mut(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    };
    if ok == 0 || out_blob.pb_data.is_null() {
        let code = unsafe { GetLastError() };
        return Err(format!("DPAPI 解密失败 (错误码 {})", code));
    }
    let _guard = LocalMemGuard(out_blob.pb_data as *mut c_void);
    let slice = unsafe { std::slice::from_raw_parts(out_blob.pb_data, out_blob.cb_data as usize) };
    String::from_utf8(slice.to_vec()).map_err(|e| format!("密码 UTF-8 解码失败: {}", e))
}

/// 通过 Win32 CredWriteW 静默写入 Windows 凭据管理器（替代 cmdkey.exe，杜绝命令行明文泄露）
pub fn write_rdp_credential(target: &str, username: &str, password: &str) -> Result<(), String> {
    let mut target_w = to_wide_null(OsStr::new(target));
    let mut user_w = to_wide_null(OsStr::new(username));
    // Windows TERMSRV Generic 凭据密码存储为 UTF-16 LE 原始字节（不含尾部 NUL）
    let mut pass_bytes: Vec<u8> = password
        .encode_utf16()
        .flat_map(|u| u.to_le_bytes())
        .collect();

    let cred = CredentialW {
        flags: 0,
        cred_type: CRED_TYPE_GENERIC,
        target_name: target_w.as_mut_ptr(),
        comment: ptr::null_mut(),
        last_written: FileTime {
            dw_low_date_time: 0,
            dw_high_date_time: 0,
        },
        credential_blob_size: pass_bytes.len() as u32,
        credential_blob: if pass_bytes.is_empty() {
            ptr::null_mut()
        } else {
            pass_bytes.as_mut_ptr()
        },
        persist: CRED_PERSIST_LOCAL_MACHINE,
        attribute_count: 0,
        attributes: ptr::null_mut(),
        target_alias: ptr::null_mut(),
        user_name: user_w.as_mut_ptr(),
    };

    let ok = unsafe { CredWriteW(&cred, 0) };
    // 使用 write_volatile 清空堆上密码字节，避免 opt-level="z" 死存储消除
    for b in &mut pass_bytes {
        unsafe {
            ptr::write_volatile(b, 0);
        }
    }
    if ok == 0 {
        let code = unsafe { GetLastError() };
        return Err(format!("写入 Windows 凭据失败 (错误码 {})", code));
    }
    Ok(())
}

/// 删除 Windows 凭据管理器中的指定目标（不存在时视为成功）
pub fn delete_rdp_credential(target: &str) -> Result<(), String> {
    let target_w = to_wide_null(OsStr::new(target));
    let ok = unsafe { CredDeleteW(target_w.as_ptr(), CRED_TYPE_GENERIC, 0) };
    if ok == 0 {
        let code = unsafe { GetLastError() };
        if code == ERROR_NOT_FOUND {
            return Ok(());
        }
        return Err(format!("清理 Windows 凭据失败 (错误码 {})", code));
    }
    Ok(())
}

/// 通过 SHGetKnownFolderPath 获取真实桌面目录（完整兼容 OneDrive 重定向与自定义桌面位置）
pub fn get_desktop_dir() -> Result<PathBuf, String> {
    let mut raw_ptr: *mut u16 = ptr::null_mut();
    let hr = unsafe { SHGetKnownFolderPath(&FOLDERID_DESKTOP, 0, ptr::null_mut(), &mut raw_ptr) };
    if hr == 0 && !raw_ptr.is_null() {
        let _mem = CoTaskMemGuard(raw_ptr as *mut c_void);
        return Ok(PathBuf::from(wide_ptr_to_os_string(raw_ptr)));
    }
    std::env::var("USERPROFILE")
        .map(|u| PathBuf::from(u).join("Desktop"))
        .map_err(|_| "无法定位当前用户的桌面目录".to_string())
}

/// Windows 原生原子替换写盘（MoveFileExW + REPLACE_EXISTING + WRITE_THROUGH，带 3 次短退避防杀软瞬时锁）
pub fn atomic_replace_file(src: &Path, dst: &Path) -> Result<(), String> {
    let src_w = to_wide_null(src.as_os_str());
    let dst_w = to_wide_null(dst.as_os_str());
    let mut last_code: u32 = 0;
    for attempt in 0..3 {
        let ok = unsafe {
            MoveFileExW(
                src_w.as_ptr(),
                dst_w.as_ptr(),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        };
        if ok != 0 {
            return Ok(());
        }
        last_code = unsafe { GetLastError() };
        if attempt < 2 && matches!(last_code, 5 | 32 | 33) {
            std::thread::sleep(Duration::from_millis(50 * (attempt as u64 + 1)));
        } else {
            break;
        }
    }
    Err(format!("原子保存文件失败 (错误码 {})", last_code))
}

/// 智能解码 Windows 文本/命令输出字节（兼容 UTF-16 LE BOM、UTF-8 与系统默认 ANSI/GBK）
pub fn decode_windows_bytes(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    // 1. UTF-16 LE BOM
    if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xFE {
        let u16s: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&u16s);
    }
    // 2. UTF-8 (带或不带 BOM)
    let utf8_slice = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    if let Ok(s) = std::str::from_utf8(utf8_slice) {
        return s.to_string();
    }
    // 3. 系统默认代码页（中文 Windows 为 CP936/GBK）
    let needed = unsafe {
        MultiByteToWideChar(
            CP_ACP,
            0,
            bytes.as_ptr(),
            bytes.len() as i32,
            ptr::null_mut(),
            0,
        )
    };
    if needed > 0 {
        let mut buf = vec![0u16; needed as usize];
        let written = unsafe {
            MultiByteToWideChar(
                CP_ACP,
                0,
                bytes.as_ptr(),
                bytes.len() as i32,
                buf.as_mut_ptr(),
                needed,
            )
        };
        if written > 0 {
            return String::from_utf16_lossy(&buf[..written as usize]);
        }
    }
    String::from_utf8_lossy(bytes).into_owned()
}

/// 读取可能为 UTF-8 或系统 ANSI/GBK 编码的本地文本文件（如 VMware .vmx / inventory.vmls）
pub fn read_text_auto_encoding(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("读取文件失败: {}", e))?;
    Ok(decode_windows_bytes(&bytes))
}

/// 将 RGB 转为 Win32 COLORREF (0x00BBGGRR)
pub(crate) fn rgb_to_colorref(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

unsafe fn apply_dark_dwm_frame(
    hwnd_ptr: *mut c_void,
    caption_ref: u32,
    border_ref: u32,
    text_ref: u32,
) {
    let dark_on: i32 = 1;
    let _ = dwm_set_attr(hwnd_ptr, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark_on);
    let _ = dwm_set_attr(hwnd_ptr, DWMWA_USE_IMMERSIVE_DARK_MODE_BEFORE_20H1, &dark_on);
    let _ = dwm_set_attr(hwnd_ptr, DWMWA_CAPTION_COLOR, &caption_ref);
    let _ = dwm_set_attr(hwnd_ptr, DWMWA_BORDER_COLOR, &border_ref);
    let _ = dwm_set_attr(hwnd_ptr, DWMWA_TEXT_COLOR, &text_ref);
}

unsafe fn apply_dark_class_brush(hwnd_ptr: *mut c_void, bg_ref: u32) {
    static DARK_BG_BRUSH: OnceLock<usize> = OnceLock::new();
    let brush_raw = *DARK_BG_BRUSH.get_or_init(|| CreateSolidBrush(bg_ref) as usize);
    if brush_raw == 0 {
        return;
    }
    let brush_ptr = brush_raw as *mut c_void;
    #[cfg(target_pointer_width = "64")]
    {
        SetClassLongPtrW(hwnd_ptr, GCLP_HBRBACKGROUND, brush_raw as isize);
    }
    #[cfg(target_pointer_width = "32")]
    {
        SetClassLongW(hwnd_ptr, GCLP_HBRBACKGROUND, brush_raw as i32);
    }
    let mut rc = RectW {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    if GetClientRect(hwnd_ptr, &mut rc) != 0 {
        let hdc = GetDC(hwnd_ptr);
        if !hdc.is_null() {
            FillRect(hdc, &rc, brush_ptr);
            ReleaseDC(hwnd_ptr, hdc);
        }
    }
}

fn should_keep_cloaked(cloaked: bool, frames_remaining: u8, elapsed: Duration) -> bool {
    cloaked && frames_remaining > 0 && elapsed < Duration::from_millis(CLOAK_TIMEOUT_MS)
}

/// Windows 零闪白启动护盾（DWMWA_CLOAK + 深色标题栏 + 曜石窗口类背景画刷）：
/// - `eframe 0.29` 在首帧 `gl_surface.swap_buffers()` 前调用 `ShowWindow(SW_SHOW)`，容易露出一瞬白屏；
/// - 创建窗口后、首帧渲染前立刻披上 `DWMWA_CLOAK` 隐身斗篷，同步刷好深色标题栏与深色背景刷；
/// - 待 2 帧完成 OpenGL 双缓冲交换并正式提交至 DWM 后瞬间解除斗篷，彻底消灭启动闪白及缩放白边；
/// - 内置超时安全阀与 `Drop` 自动解除，确保绝不会出现窗口卡住不显示的情况。
pub struct StartupWindowCloak {
    hwnd: isize,
    frames_remaining: u8,
    first_tick_at: Option<Instant>,
    cloaked: bool,
}

impl StartupWindowCloak {
    pub fn attach(
        hwnd: Option<isize>,
        bg_rgb: (u8, u8, u8),
        caption_rgb: (u8, u8, u8),
        border_rgb: (u8, u8, u8),
        text_rgb: (u8, u8, u8),
    ) -> Self {
        let Some(hwnd_val) = hwnd.filter(|&h| h != 0) else {
            return Self {
                hwnd: 0,
                frames_remaining: 0,
                first_tick_at: None,
                cloaked: false,
            };
        };

        let hwnd_ptr = hwnd_val as *mut c_void;
        let bg_ref = rgb_to_colorref(bg_rgb.0, bg_rgb.1, bg_rgb.2);
        let caption_ref = rgb_to_colorref(caption_rgb.0, caption_rgb.1, caption_rgb.2);
        let border_ref = rgb_to_colorref(border_rgb.0, border_rgb.1, border_rgb.2);
        let text_ref = rgb_to_colorref(text_rgb.0, text_rgb.1, text_rgb.2);

        let cloaked = unsafe {
            let cloak_on: i32 = 1;
            let cloak_hr = dwm_set_attr(hwnd_ptr, DWMWA_CLOAK, &cloak_on);
            apply_dark_dwm_frame(hwnd_ptr, caption_ref, border_ref, text_ref);
            apply_dark_class_brush(hwnd_ptr, bg_ref);
            cloak_hr == 0
        };

        Self {
            hwnd: hwnd_val,
            frames_remaining: if cloaked { CLOAK_WARMUP_FRAMES } else { 0 },
            first_tick_at: None,
            cloaked,
        }
    }

    pub fn is_cloaked(&self) -> bool {
        self.cloaked
    }

    /// 在每帧 `App::update` 开头调用：前 2 帧返回 `true` 驱动连续重绘以完成双缓冲交换，第 3 帧瞬间显形并确保置前
    pub fn tick_needs_repaint(&mut self) -> bool {
        if !self.cloaked {
            return false;
        }
        let started = *self.first_tick_at.get_or_insert_with(Instant::now);
        if should_keep_cloaked(self.cloaked, self.frames_remaining, started.elapsed()) {
            self.frames_remaining -= 1;
            return true;
        }
        self.reveal_and_show();
        false
    }

    /// 解除 DWM 隐身斗篷并确保窗口立即可见且置前（根治部分场景解斗篷后窗口停留后台或未激活的问题）
    pub fn reveal_and_show(&mut self) {
        if !self.cloaked || self.hwnd == 0 {
            self.cloaked = false;
            return;
        }
        self.cloaked = false;
        show_and_focus_hwnd(self.hwnd);
    }

    /// 仅解除 DWM 隐身斗篷而不强制显窗（供静默隐藏进托盘或 Drop 清理时使用）
    pub fn reveal_now(&mut self) {
        if !self.cloaked || self.hwnd == 0 {
            self.cloaked = false;
            return;
        }
        unsafe {
            uncloak_hwnd(self.hwnd as *mut c_void);
        }
        self.cloaked = false;
    }
}

impl Drop for StartupWindowCloak {
    fn drop(&mut self) {
        self.reveal_now();
    }
}

/// 为当前进程显式声明 Windows AppUserModelID（必须在创建任何窗口前调用）：
/// 让主程序与桌面生成的 RemoteApp `.lnk` 快捷方式彻底解耦，避免任务栏误借用第三方应用快捷方式图标。
pub fn set_current_process_aumid(app_id: &str) {
    if app_id.trim().is_empty() {
        return;
    }
    let wide = to_wide_null(OsStr::new(app_id.trim()));
    unsafe {
        let _ = SetCurrentProcessExplicitAppUserModelID(wide.as_ptr());
    }
}

/// 主程序单实例互斥锁守卫（仅用于主管理窗口，不限制 `--launch` / `--desktop` 快捷方式并行启动）：
/// 防止用户同时双开两个主界面互相覆盖 `store.json` 导致虚拟机已发布应用列表错位。
pub struct SingleInstanceGuard {
    handle: *mut c_void,
}

impl SingleInstanceGuard {
    /// 尝试获取命名互斥锁；若已有主程序实例正在运行则返回 `None`
    pub fn try_acquire(mutex_name: &str) -> Option<Self> {
        let wide = to_wide_null(OsStr::new(mutex_name));
        unsafe {
            let handle = CreateMutexW(ptr::null_mut(), 0, wide.as_ptr());
            if handle.is_null() {
                // 创建失败时不阻断正常启动
                return Some(Self {
                    handle: ptr::null_mut(),
                });
            }
            if GetLastError() == ERROR_ALREADY_EXISTS {
                let _ = CloseHandle(handle);
                return None;
            }
            Some(Self { handle })
        }
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe {
                let _ = CloseHandle(self.handle);
            }
            self.handle = ptr::null_mut();
        }
    }
}

/// 跨进程命名互斥锁守卫（用于保护 `store.json` 在主程序与并行桌面快捷方式之间的读-改-写原子性）
pub struct NamedMutexLock {
    handle: *mut c_void,
    locked: bool,
}

impl NamedMutexLock {
    /// 获取并等待跨进程命名互斥锁（最长等待 `timeout_ms` 毫秒，支持 WAIT_ABANDONED 恢复）
    pub fn acquire(name: &str, timeout_ms: u32) -> Self {
        const WAIT_OBJECT_0: u32 = 0x0000_0000;
        const WAIT_ABANDONED: u32 = 0x0000_0080;
        let wide = to_wide_null(OsStr::new(name));
        unsafe {
            let handle = CreateMutexW(ptr::null_mut(), 0, wide.as_ptr());
            if handle.is_null() {
                return Self {
                    handle: ptr::null_mut(),
                    locked: false,
                };
            }
            let wait_res = WaitForSingleObject(handle, timeout_ms);
            let locked = wait_res == WAIT_OBJECT_0 || wait_res == WAIT_ABANDONED;
            Self { handle, locked }
        }
    }
}

impl Drop for NamedMutexLock {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe {
                if self.locked {
                    let _ = ReleaseMutex(self.handle);
                }
                let _ = CloseHandle(self.handle);
            }
            self.handle = ptr::null_mut();
            self.locked = false;
        }
    }
}

/// 在管理员提权运行场景下，显式放行低权限进程（如 `explorer.exe` 的 `TaskbarCreated` 或普通权限二次唤醒）消息
pub fn allow_window_message_uipi(hwnd: *mut c_void, msg: u32) {
    const MSGFLT_ALLOW: u32 = 1;
    if !hwnd.is_null() && msg != 0 {
        unsafe {
            let _ = ChangeWindowMessageFilterEx(hwnd, msg, MSGFLT_ALLOW, ptr::null_mut());
        }
    }
}

fn current_process_exe_file_name() -> String {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "vmware-remoteapp.exe".to_string())
}

struct OwnWindowFindCtx {
    target_title: String,
    expected_exe: String,
    found_hwnd: *mut c_void,
}

unsafe extern "system" fn enum_own_main_window_proc(hwnd: *mut c_void, lparam: isize) -> i32 {
    let ctx = &mut *(lparam as *mut OwnWindowFindCtx);
    let len = GetWindowTextLengthW(hwnd);
    if len <= 0 || len > 512 {
        return 1;
    }
    let mut buf = vec![0u16; (len as usize) + 1];
    let got = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
    if got <= 0 {
        return 1;
    }
    let title = String::from_utf16_lossy(&buf[..got as usize]);
    if title != ctx.target_title {
        return 1;
    }
    let mut pid: u32 = 0;
    let _ = GetWindowThreadProcessId(hwnd, &mut pid);
    if pid == 0 {
        return 1;
    }
    let is_own = process_image_file_name(pid)
        .map(|n| {
            n.eq_ignore_ascii_case(&ctx.expected_exe)
                || n.eq_ignore_ascii_case("vmware-remoteapp.exe")
        })
        .unwrap_or(false);
    if is_own {
        ctx.found_hwnd = hwnd;
        return 0;
    }
    1
}

/// 精准定位属于本程序进程的主窗口 HWND（校验标题 + 进程名，绝不误匹配同名资源管理器文件夹）
fn find_own_main_window_by_title(title: &str) -> *mut c_void {
    let mut ctx = OwnWindowFindCtx {
        target_title: title.to_string(),
        expected_exe: current_process_exe_file_name(),
        found_hwnd: ptr::null_mut(),
    };
    unsafe {
        let _ = EnumWindows(
            enum_own_main_window_proc,
            (&mut ctx as *mut OwnWindowFindCtx) as isize,
        );
    }
    ctx.found_hwnd
}

/// 检测到已有主程序实例时，优先通过专属托盘窗口消息精准唤醒，再按标题+进程名匹配主窗口（绝不被同名文件夹截胡）
pub fn activate_existing_window_by_title(title: &str, tray_class_name: &str) -> bool {
    let tray_class_w = to_wide_null(OsStr::new(tray_class_name));
    unsafe {
        let tray_hwnd = FindWindowW(tray_class_w.as_ptr(), ptr::null());
        if !tray_hwnd.is_null() {
            post_message_raw(tray_hwnd, ffi::WM_TRAY_SHOW_MAIN, 0, 0);
            return true;
        }
    }
    let hwnd = find_own_main_window_by_title(title);
    if !hwnd.is_null() {
        show_and_focus_hwnd(hwnd as isize);
        return true;
    }
    false
}

/// 将指定顶层窗口隐藏到后台（从任务栏移除，供系统托盘驻留使用）
pub fn hide_window_hwnd(hwnd: isize) {
    if hwnd != 0 {
        unsafe {
            let _ = ShowWindow(hwnd as *mut c_void, SW_HIDE);
        }
    }
}

/// 查询指定顶层窗口当前是否处于可见状态
pub fn is_window_visible_hwnd(hwnd: isize) -> bool {
    if hwnd == 0 {
        return false;
    }
    unsafe { IsWindowVisible(hwnd as *mut c_void) != 0 }
}

/// 查询指定顶层窗口当前是否处于最小化状态
pub fn is_window_iconic_hwnd(hwnd: isize) -> bool {
    if hwnd == 0 {
        return false;
    }
    unsafe { IsIconic(hwnd as *mut c_void) != 0 }
}

/// 将指定顶层窗口显示、解除可能残留的 DWM 隐身斗篷、还原最小化并拉到前台聚焦
pub fn show_and_focus_hwnd(hwnd: isize) {
    if hwnd == 0 {
        return;
    }
    let h = hwnd as *mut c_void;
    unsafe {
        uncloak_hwnd(h);
        if IsIconic(h) != 0 {
            let _ = ShowWindow(h, SW_RESTORE);
        } else {
            let _ = ShowWindow(h, SW_SHOW);
        }
        let _ = BringWindowToTop(h);
        let _ = SetForegroundWindow(h);
    }
}

/// 检测到已有旧版主程序在运行（可能隐藏在系统托盘中）时，请求其优雅退出以由新版接管：
/// 1. 优先向托盘宿主窗口投递 `WM_TRAY_FORCE_EXIT`（即使主窗隐身在托盘也能安全落盘并退出）；
/// 2. 同步向主窗口投递 `WM_CLOSE`（兼容未开启托盘的运行态）。
pub fn request_existing_instance_exit(main_title: &str, tray_class_name: &str) -> bool {
    let mut signaled = false;
    let tray_class_w = to_wide_null(OsStr::new(tray_class_name));
    unsafe {
        let tray_hwnd = FindWindowW(tray_class_w.as_ptr(), ptr::null());
        if !tray_hwnd.is_null() {
            post_message_raw(tray_hwnd, ffi::WM_TRAY_FORCE_EXIT, 0, 0);
            signaled = true;
        }
    }
    let main_hwnd = find_own_main_window_by_title(main_title);
    if !main_hwnd.is_null() {
        post_message_raw(main_hwnd, WM_CLOSE, 0, 0);
        signaled = true;
    }
    signaled
}

/// 向指定窗口投递原生 WM_CLOSE（即使窗口隐藏在系统托盘中也能准确唤醒主事件循环执行退出）
pub fn post_close_hwnd(hwnd: isize) {
    if hwnd != 0 {
        post_message_raw(hwnd as *mut c_void, WM_CLOSE, 0, 0);
    }
}

/// 向隐藏/最小化的主窗口补发一次合成 WM_PAINT，用于排空被 Windows 忽略的 RDW_INTERNALPAINT，
/// 让 eframe 立即跑完早退帧并返回 ControlFlow::Wait 回到 0% CPU 深度休眠态。
pub fn post_paint_hwnd(hwnd: isize) {
    if hwnd != 0 {
        post_message_raw(hwnd as *mut c_void, ffi::WM_PAINT, 0, 0);
    }
}

/// 复制当前线程（主 UI 线程）的只读查询句柄，供后台安全阀读取线程 CPU 时间（0 表示失败）
pub fn duplicate_current_thread_query_handle() -> isize {
    unsafe {
        let proc = GetCurrentProcess();
        let thread = GetCurrentThread();
        let mut dup: *mut c_void = ptr::null_mut();
        if DuplicateHandle(
            proc,
            thread,
            proc,
            &mut dup,
            THREAD_QUERY_LIMITED_INFORMATION,
            0,
            0,
        ) != 0
        {
            dup as isize
        } else {
            0
        }
    }
}

/// 纯内核态读取指定线程累计（内核态 + 用户态）CPU 时间（单位：100 纳秒）
pub fn query_thread_cpu_time_100ns(thread_handle: isize) -> Option<u64> {
    if thread_handle == 0 {
        return None;
    }
    let mut creation = FileTime {
        dw_low_date_time: 0,
        dw_high_date_time: 0,
    };
    let mut exit = FileTime {
        dw_low_date_time: 0,
        dw_high_date_time: 0,
    };
    let mut kernel = FileTime {
        dw_low_date_time: 0,
        dw_high_date_time: 0,
    };
    let mut user = FileTime {
        dw_low_date_time: 0,
        dw_high_date_time: 0,
    };
    let ok = unsafe {
        GetThreadTimes(
            thread_handle as *mut c_void,
            &mut creation,
            &mut exit,
            &mut kernel,
            &mut user,
        )
    };
    if ok == 0 {
        return None;
    }
    let k = ((kernel.dw_high_date_time as u64) << 32) | (kernel.dw_low_date_time as u64);
    let u = ((user.dw_high_date_time as u64) << 32) | (user.dw_low_date_time as u64);
    Some(k.saturating_add(u))
}

/// 安全释放原生 Win32 句柄
pub fn close_handle_raw(handle: isize) {
    if handle != 0 {
        unsafe {
            let _ = CloseHandle(handle as *mut c_void);
        }
    }
}

/// 纯函数：判断主窗口当前是否处于可正常接收 WM_PAINT 的前台/可见非最小化态
pub(crate) fn should_request_repaint_for_window(
    visible_flag: bool,
    hwnd_visible: bool,
    hwnd_iconic: bool,
) -> bool {
    visible_flag && hwnd_visible && !hwnd_iconic
}

/// 仅当主窗口处于可见且未最小化状态时才请求 egui 重绘（适合进度文字、倒计时等纯视觉刷新）；
/// 窗口隐藏在系统托盘或最小化期间零唤醒，彻底避免触发 eframe 0.29 在 Windows 隐藏窗口上的 ControlFlow::Poll 空转。
pub fn request_repaint_if_visible(
    ctx: &eframe::egui::Context,
    main_window_visible: &AtomicBool,
    main_hwnd: Option<isize>,
) {
    let visible_flag = main_window_visible.load(Ordering::Acquire);
    let (hwnd_visible, hwnd_iconic) = match main_hwnd {
        Some(hwnd) if hwnd != 0 => (is_window_visible_hwnd(hwnd), is_window_iconic_hwnd(hwnd)),
        _ => (true, false),
    };
    if should_request_repaint_for_window(visible_flag, hwnd_visible, hwnd_iconic) {
        ctx.request_repaint();
    }
}

/// 唤醒主线程消费必须处理的后台业务完成事件（如释放 vm.busy、持久化 store.json、同步托盘/空闲监控快照）：
/// - 主窗口可见且未最小化时：正常调用 `ctx.request_repaint()`；
/// - 主窗口隐藏在托盘或最小化时：不走 `request_repaint()`（避免推入 ControlFlow::Poll），
///   改为投递 1 次合成 `WM_PAINT`，主线程执行一次零绘制早退帧完成状态消费与落盘后立即归回 0% CPU 深度休眠。
pub fn wake_ui_for_state_event(
    ctx: &eframe::egui::Context,
    main_window_visible: &AtomicBool,
    main_hwnd: Option<isize>,
) {
    let visible_flag = main_window_visible.load(Ordering::Acquire);
    let (hwnd_visible, hwnd_iconic) = match main_hwnd {
        Some(hwnd) if hwnd != 0 => (is_window_visible_hwnd(hwnd), is_window_iconic_hwnd(hwnd)),
        _ => (true, false),
    };
    if should_request_repaint_for_window(visible_flag, hwnd_visible, hwnd_iconic) {
        ctx.request_repaint();
    } else if let Some(hwnd) = main_hwnd {
        if hwnd != 0 {
            post_paint_hwnd(hwnd);
        }
    }
}

/// 构造写入 Windows 启动项注册表的标准命令行（用双引号包裹路径，兼容含空格与中文目录）
fn build_autostart_command(exe_path: &Path) -> String {
    format!("\"{}\" --autostart", exe_path.display())
}

/// 将当前用户开机自启状态同步写入 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`（无需管理员权限）
fn sync_windows_autostart_for_value(
    value_name: &str,
    enabled: bool,
    exe_path: &Path,
) -> Result<(), String> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if enabled {
        let (run_key, _) = hkcu
            .create_subkey(AUTOSTART_RUN_SUBKEY)
            .map_err(|e| format!("无法打开当前用户启动项注册表：{}", e))?;
        let cmd = build_autostart_command(exe_path);
        run_key
            .set_value(value_name, &cmd)
            .map_err(|e| format!("写入开机自启注册表失败：{}", e))?;
        Ok(())
    } else {
        match hkcu.open_subkey_with_flags(AUTOSTART_RUN_SUBKEY, KEY_SET_VALUE) {
            Ok(run_key) => match run_key.delete_value(value_name) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(format!("移除开机自启注册表失败：{}", e)),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("无法访问当前用户启动项注册表：{}", e)),
        }
    }
}

/// 读取当前用户启动项注册表中指定键的命令行内容
fn read_windows_autostart_for_value(value_name: &str) -> Option<String> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let run_key = hkcu
        .open_subkey_with_flags(AUTOSTART_RUN_SUBKEY, KEY_READ)
        .ok()?;
    run_key.get_value::<String, _>(value_name).ok()
}

/// 同步本程序的开机自启持久化状态到 Windows 当前用户启动项（统一指向固定稳定副本，移动/删除原文件不失效）
pub fn sync_windows_autostart(enabled: bool) -> Result<(), String> {
    let exe = crate::store::effective_stable_exe_path()?;
    sync_windows_autostart_for_value(AUTOSTART_REG_VALUE_NAME, enabled, &exe)
}

/// 查询当前用户启动项注册表中本程序是否已登记自启
pub fn is_windows_autostart_registered() -> bool {
    read_windows_autostart_for_value(AUTOSTART_REG_VALUE_NAME)
        .map(|v| !v.trim().is_empty())
        .unwrap_or(false)
}

/// 将只读系统文件（如 Windows 字体 `msyh.ttc` / `consola.ttf`）以共享只读文件映射方式载入进程地址空间：
/// - 归属于 OS 文件共享页而非进程私有堆内存，立省 ~19 MB Private Working Set；
/// - 操作系统按 4KB 页按需换入实际用到的字形区域，未使用的生僻字不占物理内存；
/// - 同路径全局去重且只读共享（不带写/删共享标志），保证 `&'static [u8]` 生命周期内存安全。
pub fn map_readonly_static(path: &Path) -> Option<&'static [u8]> {
    static MAPPED_CACHE: OnceLock<Mutex<HashMap<PathBuf, (usize, usize)>>> = OnceLock::new();
    let cache = MAPPED_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let key = path.to_path_buf();

    let mut guard = cache.lock().ok()?;
    if let Some(&(addr, len)) = guard.get(&key) {
        return Some(unsafe { std::slice::from_raw_parts(addr as *const u8, len) });
    }

    let wide = to_wide_null(path.as_os_str());
    let invalid_handle = (-1isize) as *mut c_void;

    unsafe {
        let file = CreateFileW(
            wide.as_ptr(),
            GENERIC_READ,
            FILE_SHARE_READ,
            ptr::null_mut(),
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            ptr::null_mut(),
        );
        if file.is_null() || file == invalid_handle {
            return None;
        }
        let _file_guard = WinHandleGuard(file);

        let mut size_i64: i64 = 0;
        let ok_sz = GetFileSizeEx(file, &mut size_i64);
        if ok_sz == 0 || size_i64 <= 0 {
            return None;
        }
        let len = usize::try_from(size_i64).ok()?;

        let mapping = CreateFileMappingW(file, ptr::null_mut(), PAGE_READONLY, 0, 0, ptr::null());
        drop(_file_guard);
        if mapping.is_null() {
            return None;
        }
        let _mapping_guard = WinHandleGuard(mapping);

        let view = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, 0);
        drop(_mapping_guard);
        if view.is_null() {
            return None;
        }

        let addr = view as usize;
        guard.insert(key, (addr, len));
        Some(std::slice::from_raw_parts(addr as *const u8, len))
    }
}

/// 轻柔裁剪当前进程工作集（将初始化后已闲置的显卡着色器编译器冷页与临时页移出常驻内存）
pub fn trim_process_working_set() {
    unsafe {
        let proc_handle = GetCurrentProcess();
        let _ = SetProcessWorkingSetSizeEx(proc_handle, usize::MAX, usize::MAX, 0);
    }
}

/// 纯函数：构造 `explorer.exe` 定位文件或目录的原始命令行参数（兼容空格与中文路径）
fn build_explorer_select_args(
    path: &Path,
    file_exists: bool,
    parent_exists: bool,
) -> Result<String, String> {
    let raw = path.to_string_lossy().trim().replace('/', "\\");
    let clean = raw.replace('"', "");
    if clean.is_empty() {
        return Err("文件路径为空".into());
    }
    if file_exists {
        return Ok(format!("/select,\"{}\"", clean));
    }
    if parent_exists {
        if let Some(parent) = path.parent() {
            let parent_clean = parent
                .to_string_lossy()
                .trim()
                .replace('/', "\\")
                .replace('"', "");
            if !parent_clean.is_empty() {
                return Ok(format!("\"{}\"", parent_clean));
            }
        }
    }
    Err(format!("文件及所在目录均不存在：{}", path.display()))
}

/// 一键在 Windows 文件资源管理器中定位并选中指定文件（若文件缺失则退回打开其所在目录）
pub fn reveal_file_in_explorer(path: &Path) -> Result<(), String> {
    let file_exists = path.exists();
    let parent_exists = path.parent().map(|p| p.exists()).unwrap_or(false);
    let raw_args = build_explorer_select_args(path, file_exists, parent_exists)?;
    std::process::Command::new("explorer.exe")
        .raw_arg(&raw_args)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("无法打开资源管理器：{}", e))
}

/// 校验外部链接仅允许 http/https 协议，防止意外执行本地程序或非安全协议
fn is_safe_http_url(url: &str) -> bool {
    let u = url.trim();
    (u.starts_with("https://") || u.starts_with("http://"))
        && !u.chars().any(|c| c.is_control() || c.is_whitespace())
}

/// 通过 Win32 ShellExecuteW 使用系统默认浏览器打开外部 HTTP/HTTPS 网页链接
pub fn open_external_url(url: &str) -> Result<(), String> {
    if !is_safe_http_url(url) {
        return Err("Invalid URL scheme".into());
    }
    const SW_SHOWNORMAL: i32 = 1;
    let verb = to_wide_null(OsStr::new("open"));
    let target = to_wide_null(OsStr::new(url.trim()));
    let ret = unsafe {
        ShellExecuteW(
            0,
            verb.as_ptr(),
            target.as_ptr(),
            ptr::null(),
            ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if ret > 32 {
        Ok(())
    } else {
        Err(format!("ShellExecuteW failed (code {})", ret))
    }
}

/// 在资源管理器中打开指定文件夹（不存在时自动创建）
pub fn open_folder_in_explorer(dir: &Path) -> Result<(), String> {
    if !dir.exists() {
        let _ = std::fs::create_dir_all(dir);
    }
    std::process::Command::new("explorer.exe")
        .arg(dir)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Failed to open Explorer: {}", e))
}

/// 将 Win32 `MIB_TCPROW_OWNER_PID` 中的网络字节序 IPv4 地址与端口字段解码为标准 `(Ipv4Addr, u16)`
fn decode_tcp_remote_endpoint(raw_addr: u32, raw_port: u32) -> (Ipv4Addr, u16) {
    let ip = Ipv4Addr::from(raw_addr.to_ne_bytes());
    let port = u16::from_be((raw_port & 0xFFFF) as u16);
    (ip, port)
}

/// 查询宿主机当前所有 IPv4 TCP 非监听连接行 `(state, remote_ip, remote_port, owning_pid)`
/// 注意：`TCP_TABLE_OWNER_PID_CONNECTIONS = 4`（0 是 LISTENER，切勿混淆！）
/// 对 `ERROR_INSUFFICIENT_BUFFER` 做最多 3 次自动重试，API 失败时返回 `None` 避免误判无连接
fn list_ipv4_tcp_connections_with_pid() -> Option<Vec<(u32, Ipv4Addr, u16, u32)>> {
    const AF_INET: u32 = 2;
    const TCP_TABLE_OWNER_PID_CONNECTIONS: u32 = 4;
    const ERROR_INSUFFICIENT_BUFFER: u32 = 122;

    let mut buf_size: u32 = 0;
    unsafe {
        let r0 = GetExtendedTcpTable(
            ptr::null_mut(),
            &mut buf_size,
            0,
            AF_INET,
            TCP_TABLE_OWNER_PID_CONNECTIONS,
            0,
        );
        if r0 != ERROR_INSUFFICIENT_BUFFER && r0 != 0 {
            return None;
        }
        if buf_size < 4 {
            return Some(Vec::new());
        }

        let mut buf: Vec<u8> = Vec::new();
        let mut ok = false;
        for _ in 0..3 {
            let alloc_len = buf_size.saturating_add(4096) as usize;
            buf.resize(alloc_len, 0);
            buf_size = alloc_len as u32;
            let r1 = GetExtendedTcpTable(
                buf.as_mut_ptr() as *mut c_void,
                &mut buf_size,
                0,
                AF_INET,
                TCP_TABLE_OWNER_PID_CONNECTIONS,
                0,
            );
            if r1 == 0 {
                ok = true;
                break;
            }
            if r1 != ERROR_INSUFFICIENT_BUFFER {
                return None;
            }
        }
        if !ok || (buf_size as usize) < 4 {
            return None;
        }

        let count = u32::from_ne_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
        let row_size = std::mem::size_of::<MibTcpRowOwnerPid>();
        let max_rows = (buf.len().saturating_sub(4)) / row_size;
        let rows_n = count.min(max_rows);
        let mut out = Vec::with_capacity(rows_n);
        for i in 0..rows_n {
            let offset = 4 + i * row_size;
            let row = ptr::read_unaligned(buf.as_ptr().add(offset) as *const MibTcpRowOwnerPid);
            let (ip, port) = decode_tcp_remote_endpoint(row.dw_remote_addr, row.dw_remote_port);
            out.push((row.dw_state, ip, port, row.dw_owning_pid));
        }
        Some(out)
    }
}

/// 查询宿主机当前所有处于 `ESTABLISHED` 状态的 IPv4 TCP 远端端点（纯 Win32 API，耗时 < 0.2ms，零子进程）
/// API 调用异常时返回 `None`，供调用方 fail-safe 跳过判定绝不误杀活跃会话
pub fn list_established_ipv4_remotes() -> Option<HashSet<(Ipv4Addr, u16)>> {
    const MIB_TCP_STATE_ESTAB: u32 = 5;
    Some(
        list_ipv4_tcp_connections_with_pid()?
            .into_iter()
            .filter_map(|(st, ip, port, _)| (st == MIB_TCP_STATE_ESTAB).then_some((ip, port)))
            .collect(),
    )
}

/// 按目标 `(ip, port)` 集合精准查询宿主机上处于 `ESTABLISHED` 状态的 `mstsc.exe` 端点：
/// 先在内核 TCP 表内存中按目标端点过滤，仅对命中的 0~1 个 PID 调用 `OpenProcess`，避免扫描无关宿主机进程。
pub fn list_active_mstsc_for_endpoints(
    targets: &HashSet<(Ipv4Addr, u16)>,
) -> HashSet<(Ipv4Addr, u16)> {
    const MIB_TCP_STATE_ESTAB: u32 = 5;
    if targets.is_empty() {
        return HashSet::new();
    }
    let Some(rows) = list_ipv4_tcp_connections_with_pid() else {
        return HashSet::new();
    };
    let mut pid_is_mstsc: std::collections::HashMap<u32, bool> = std::collections::HashMap::new();
    let mut out = HashSet::new();
    for (state, ip, port, pid) in rows {
        if state != MIB_TCP_STATE_ESTAB || pid == 0 || port == 0 || !targets.contains(&(ip, port)) {
            continue;
        }
        let is_mstsc = *pid_is_mstsc.entry(pid).or_insert_with(|| {
            process_image_file_name(pid)
                .map(|n| n.eq_ignore_ascii_case("mstsc.exe"))
                .unwrap_or(false)
        });
        if is_mstsc {
            out.insert((ip, port));
        }
    }
    out
}

/// 快速检查宿主机上是否存在正在连向指定 `(ip, port)` 的活跃 `mstsc.exe` 远程会话（仅核验命中目标端点的 PID）
pub fn has_active_mstsc_for_endpoint(ip: &str, port: u16) -> bool {
    const MIB_TCP_STATE_ESTAB: u32 = 5;
    let Ok(target_ip) = ip.trim().parse::<Ipv4Addr>() else {
        return false;
    };
    if port == 0 {
        return false;
    }
    let Some(rows) = list_ipv4_tcp_connections_with_pid() else {
        return false;
    };
    let mut checked_pids = HashSet::new();
    for (state, rip, rport, pid) in rows {
        if state != MIB_TCP_STATE_ESTAB || pid == 0 || rip != target_ip || rport != port {
            continue;
        }
        if !checked_pids.insert(pid) {
            continue;
        }
        if process_image_file_name(pid)
            .map(|n| n.eq_ignore_ascii_case("mstsc.exe"))
            .unwrap_or(false)
        {
            return true;
        }
    }
    false
}

fn process_image_file_name(pid: u32) -> Option<String> {
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    if pid == 0 {
        return None;
    }
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len) != 0;
        let _ = CloseHandle(h);
        if !ok || len == 0 {
            return None;
        }
        let full = String::from_utf16_lossy(&buf[..len as usize]);
        Path::new(&full)
            .file_name()
            .and_then(|s| s.to_str())
            .map(|s| s.to_string())
    }
}

/// 精准断开宿主机上仅连向目标 `(ip, port)` 的 `mstsc.exe` 进程，
/// 避免虚拟机挂起/关机/断电后 Windows 延迟弹出「RemoteApp 连接已断开 (0x204)」报错窗，
/// 且绝不误伤连接到其他虚拟机或远程服务器的 `mstsc.exe`
pub fn disconnect_mstsc_sessions_for_endpoint(ip: &str, port: u16) -> usize {
    const MIB_TCP_STATE_LISTEN: u32 = 2;
    const PROCESS_TERMINATE: u32 = 0x0001;
    const SYNCHRONIZE: u32 = 0x0010_0000;

    let Ok(target_ip) = ip.trim().parse::<Ipv4Addr>() else {
        return 0;
    };
    if port == 0 {
        return 0;
    }

    let Some(rows) = list_ipv4_tcp_connections_with_pid() else {
        return 0;
    };
    let mut pids: HashSet<u32> = HashSet::new();
    for (state, remote_ip, remote_port, pid) in rows {
        if state != MIB_TCP_STATE_LISTEN
            && remote_ip == target_ip
            && remote_port == port
            && pid != 0
        {
            pids.insert(pid);
        }
    }

    let mut terminated = 0usize;
    for pid in pids {
        let is_mstsc = process_image_file_name(pid)
            .map(|n| n.eq_ignore_ascii_case("mstsc.exe"))
            .unwrap_or(false);
        if !is_mstsc {
            continue;
        }
        unsafe {
            let h = OpenProcess(PROCESS_TERMINATE | SYNCHRONIZE, 0, pid);
            if !h.is_null() {
                if TerminateProcess(h, 0) != 0 {
                    let _ = WaitForSingleObject(h, 500);
                    terminated += 1;
                }
                let _ = CloseHandle(h);
            }
        }
    }
    terminated
}

fn is_vmware_vmx_exe_name(name: &str) -> bool {
    name.eq_ignore_ascii_case("vmware-vmx.exe")
        || name.eq_ignore_ascii_case("vmware-vmx-debug.exe")
        || name.eq_ignore_ascii_case("vmware-vmx-stats.exe")
}

/// 纯 Win32 内核进程快照：返回当前所有正在运行的 VMware 虚拟机核心进程 (`vmware-vmx*.exe`) PID 升序列表
/// 耗时约 0.3ms、零子进程，用于托盘后台自动感知 VMware 开关机变更
pub fn list_vmware_vmx_pids() -> Vec<u32> {
    const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
    const INVALID_HANDLE_VALUE: isize = -1;

    let mut pids = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap.is_null() || snap as isize == INVALID_HANDLE_VALUE {
            return pids;
        }
        let mut entry = ProcessEntry32W {
            dw_size: std::mem::size_of::<ProcessEntry32W>() as u32,
            cnt_usage: 0,
            th32_process_id: 0,
            th32_default_heap_id: 0,
            th32_module_id: 0,
            cnt_threads: 0,
            th32_parent_process_id: 0,
            pc_pri_class_base: 0,
            dw_flags: 0,
            sz_exe_file: [0u16; 260],
        };
        if Process32FirstW(snap, &mut entry) != 0 {
            loop {
                let nul = entry
                    .sz_exe_file
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.sz_exe_file.len());
                let name = String::from_utf16_lossy(&entry.sz_exe_file[..nul]);
                if is_vmware_vmx_exe_name(&name) {
                    pids.push(entry.th32_process_id);
                }
                if Process32NextW(snap, &mut entry) == 0 {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
    }
    pids.sort_unstable();
    pids.dedup();
    pids
}

/// 读取运行中的 `vmware.exe` / `vmplayer.exe` / `vmware-vmx*.exe` 进程所在目录列表（帮助绿色版/非 C 盘精简版自动找到安装目录）
pub fn list_running_vmware_install_dirs() -> Vec<PathBuf> {
    const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
    const INVALID_HANDLE_VALUE: isize = -1;
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;

    let mut dirs = Vec::new();
    let mut seen = HashSet::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap.is_null() || snap as isize == INVALID_HANDLE_VALUE {
            return dirs;
        }
        let mut entry = ProcessEntry32W {
            dw_size: std::mem::size_of::<ProcessEntry32W>() as u32,
            cnt_usage: 0,
            th32_process_id: 0,
            th32_default_heap_id: 0,
            th32_module_id: 0,
            cnt_threads: 0,
            th32_parent_process_id: 0,
            pc_pri_class_base: 0,
            dw_flags: 0,
            sz_exe_file: [0u16; 260],
        };
        if Process32FirstW(snap, &mut entry) != 0 {
            loop {
                let nul = entry
                    .sz_exe_file
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.sz_exe_file.len());
                let name = String::from_utf16_lossy(&entry.sz_exe_file[..nul]);
                let is_vmware = name.eq_ignore_ascii_case("vmware.exe")
                    || name.eq_ignore_ascii_case("vmplayer.exe")
                    || is_vmware_vmx_exe_name(&name);
                if is_vmware && entry.th32_process_id != 0 {
                    let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, entry.th32_process_id);
                    if !h.is_null() {
                        let mut buf = vec![0u16; 520];
                        let mut sz = buf.len() as u32;
                        if QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut sz) != 0 && sz > 0
                        {
                            let full = String::from_utf16_lossy(&buf[..sz as usize]);
                            if let Some(dir) = Path::new(&full).parent() {
                                let k = dir.to_string_lossy().to_ascii_lowercase();
                                if seen.insert(k) {
                                    dirs.push(dir.to_path_buf());
                                }
                                if let Some(parent) = dir.parent() {
                                    let pk = parent.to_string_lossy().to_ascii_lowercase();
                                    if seen.insert(pk) {
                                        dirs.push(parent.to_path_buf());
                                    }
                                }
                            }
                        }
                        let _ = CloseHandle(h);
                    }
                }
                if Process32NextW(snap, &mut entry) == 0 {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
    }
    dirs
}

/// 剥离 VMware Workstation / Player 窗口标题后缀（全版本兼容含版本号与 Non-commercial 授权尾标）
pub fn strip_vmware_window_title_suffix(title: &str) -> Option<&str> {
    let t = title.trim();
    let (prefix, suffix) = t.rsplit_once(" - VMware ")?;
    let suffix_low = suffix.to_ascii_lowercase();
    if suffix_low.contains("workstation") || suffix_low.contains("player") {
        let clean = prefix.trim();
        if !clean.is_empty() {
            return Some(clean);
        }
    }
    None
}

fn is_vmware_gui_process(pid: u32) -> bool {
    process_image_file_name(pid)
        .map(|name| {
            name.eq_ignore_ascii_case("vmware.exe") || name.eq_ignore_ascii_case("vmplayer.exe")
        })
        .unwrap_or(false)
}

unsafe extern "system" fn enum_vmware_windows_proc(hwnd: *mut c_void, lparam: isize) -> i32 {
    if IsWindowVisible(hwnd) == 0 {
        return 1;
    }
    let title_len = GetWindowTextLengthW(hwnd);
    if title_len <= 0 || title_len > 512 {
        return 1;
    }
    let mut pid: u32 = 0;
    let _ = GetWindowThreadProcessId(hwnd, &mut pid);
    if !is_vmware_gui_process(pid) {
        return 1;
    }
    let mut buf = vec![0u16; (title_len as usize) + 1];
    let got = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
    if got > 0 {
        let title = String::from_utf16_lossy(&buf[..got as usize]);
        let titles = &mut *(lparam as *mut Vec<String>);
        titles.push(title);
    }
    1
}

/// 枚举宿主机当前所有可见的 VMware Workstation / Player 窗口标题（用于空闲自动回收时防误挂原生控制台会话）
pub fn list_visible_vmware_window_titles() -> Vec<String> {
    let mut titles: Vec<String> = Vec::new();
    unsafe {
        let _ = EnumWindows(
            enum_vmware_windows_proc,
            (&mut titles as *mut Vec<String>) as isize,
        );
    }
    titles
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_dpapi_roundtrip_and_fallback() {
        let secret = "P@ssw0rd!中文测试123";
        let enc = protect_secret(secret).expect("DPAPI 加密应成功");
        assert!(enc.starts_with(DPAPI_PREFIX));
        assert!(!enc.contains(secret));

        let dec = unprotect_secret(&enc).expect("DPAPI 解密应成功");
        assert_eq!(dec, secret);

        assert!(is_safe_http_url("https://github.com/xxblog/vmware-remoteapp"));
        assert!(is_safe_http_url("http://example.com"));
        assert!(!is_safe_http_url("file:///C:/Windows/notepad.exe"));
        assert!(!is_safe_http_url("calc.exe"));
        assert!(!is_safe_http_url("https://github.com/xx blog"));

        // 校验 TCP 远端 IP/端口解码与 VMware 窗口标题剥离
        let raw_ip = u32::from_ne_bytes([192, 168, 184, 129]);
        let raw_port = (3389u16.to_be()) as u32;
        assert_eq!(
            decode_tcp_remote_endpoint(raw_ip, raw_port),
            (Ipv4Addr::new(192, 168, 184, 129), 3389)
        );
        assert_eq!(
            std::mem::size_of::<MibTcpRowOwnerPid>(),
            24,
            "MIB_TCPROW_OWNER_PID ABI 尺寸必须为 24 字节"
        );
        #[cfg(target_pointer_width = "64")]
        assert_eq!(
            std::mem::size_of::<ProcessEntry32W>(),
            568,
            "PROCESSENTRY32W x64 ABI 尺寸必须为 568 字节"
        );
        assert!(is_vmware_vmx_exe_name("vmware-vmx.exe"));
        assert!(is_vmware_vmx_exe_name("VMWARE-VMX-DEBUG.EXE"));
        assert!(!is_vmware_vmx_exe_name("vmware.exe"));
        let _ = list_vmware_vmx_pids();
        // 真实回环 TCP 连接实测：确保 GetExtendedTcpTable 确实能抓到 ESTABLISHED 连接与当前进程 PID
        {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("绑定回环端口失败");
            let port = listener.local_addr().unwrap().port();
            let _client =
                std::net::TcpStream::connect(("127.0.0.1", port)).expect("连接回环端口失败");
            let (_server, _) = listener.accept().expect("接受回环连接失败");
            let active = list_established_ipv4_remotes().expect("查询 TCP 连接表应成功");
            assert!(
                active.contains(&(Ipv4Addr::LOCALHOST, port)),
                "list_established_ipv4_remotes 必须真实检测到活跃回环连接"
            );
            // 非 mstsc 进程绝不可被 disconnect_mstsc_sessions_for_endpoint 误杀
            assert_eq!(disconnect_mstsc_sessions_for_endpoint("127.0.0.1", port), 0);
        }
        assert_eq!(
            strip_vmware_window_title_suffix("Win10-Office - VMware Workstation"),
            Some("Win10-Office")
        );
        assert_eq!(
            strip_vmware_window_title_suffix("Win10-Office - VMware Workstation 17 Pro"),
            Some("Win10-Office")
        );
        assert_eq!(
            strip_vmware_window_title_suffix(
                "Win11 - VMware Workstation 17 Player (Non-commercial use only)"
            ),
            Some("Win11")
        );
        assert_eq!(
            strip_vmware_window_title_suffix("Win7 - VMware Player"),
            Some("Win7")
        );
        assert_eq!(strip_vmware_window_title_suffix("VMware Workstation"), None);

        // 空串保持空
        assert_eq!(protect_secret("").unwrap(), "");
        assert_eq!(unprotect_secret("").unwrap(), "");

        // 损坏密文与无前缀文本均应返回错误（拒绝静默当明文处理）
        assert!(unprotect_secret("dpapi:not_valid_base64!!!").is_err());
        assert!(unprotect_secret("legacy_plain").is_err());

        // 系统本地时间与 UI 语言探测应返回合理范围
        let (h, m, s) = get_local_hms();
        assert!(h < 24 && m < 60 && s < 60);
        assert_ne!(get_user_default_ui_lang_id(), 0);
    }

    #[test]
    fn test_decode_windows_bytes_variants() {
        // UTF-8 with BOM
        let mut utf8_bom = vec![0xEF, 0xBB, 0xBF];
        utf8_bom.extend_from_slice("你好 VMware".as_bytes());
        assert_eq!(decode_windows_bytes(&utf8_bom), "你好 VMware");

        // UTF-16 LE with BOM
        let mut u16_bom = vec![0xFF, 0xFE];
        for u in "中文测试".encode_utf16() {
            u16_bom.extend_from_slice(&u.to_le_bytes());
        }
        assert_eq!(decode_windows_bytes(&u16_bom), "中文测试");
    }

    #[test]
    fn test_get_desktop_dir_and_atomic_replace() {
        let desktop = get_desktop_dir().expect("应能定位桌面目录");
        assert!(!desktop.as_os_str().is_empty());

        let dir = std::env::temp_dir().join(format!("vmra_test_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("tmp.txt");
        let dst = dir.join("target.txt");
        std::fs::write(&dst, "old").unwrap();
        std::fs::write(&src, "new_content").unwrap();
        atomic_replace_file(&src, &dst).expect("原子替换应成功");
        assert_eq!(std::fs::read_to_string(&dst).unwrap(), "new_content");
        assert!(!src.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_rgb_to_colorref_bgr_layout() {
        // #11141B (17, 20, 27) -> Win32 COLORREF 0x00BBGGRR = 0x001B1411
        assert_eq!(rgb_to_colorref(0x11, 0x14, 0x1B), 0x001B_1411);
        // #0B0D12 -> 0x00120D0B
        assert_eq!(rgb_to_colorref(0x0B, 0x0D, 0x12), 0x0012_0D0B);
    }

    #[test]
    fn test_single_instance_mutex_prevents_duplicate() {
        let name = format!("Local\\VMRA_UnitTest_{}", uuid::Uuid::new_v4());
        let first = SingleInstanceGuard::try_acquire(&name);
        assert!(first.is_some(), "首次获取互斥锁应当成功");
        let second = SingleInstanceGuard::try_acquire(&name);
        assert!(second.is_none(), "持有期间再次获取应被拦截");
        drop(first);
        let third = SingleInstanceGuard::try_acquire(&name);
        assert!(third.is_some(), "释放后应可再次获取");
    }

    #[test]
    fn test_map_readonly_static_reads_exact_bytes() {
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
        let target = PathBuf::from(windir).join("win.ini");
        if target.exists() {
            let expected = std::fs::read(&target).expect("读取 win.ini 失败");
            let mapped = map_readonly_static(&target).expect("只读文件内存映射应成功");
            assert_eq!(mapped, expected.as_slice());
            // 第二次映射应直接命中缓存返回同一地址
            let mapped2 = map_readonly_static(&target).unwrap();
            assert_eq!(mapped.as_ptr(), mapped2.as_ptr());
        }
    }

    #[test]
    fn test_autostart_command_and_hkcu_roundtrip() {
        let exe = PathBuf::from(r"C:\Program Files\VMware RemoteApp\vmware-remoteapp.exe");
        assert_eq!(
            build_autostart_command(&exe),
            "\"C:\\Program Files\\VMware RemoteApp\\vmware-remoteapp.exe\" --autostart"
        );

        let test_val = format!("VMRA_UnitTest_AutoStart_{}", uuid::Uuid::new_v4());
        sync_windows_autostart_for_value(&test_val, true, &exe).expect("写入自启测试键应成功");
        assert_eq!(
            read_windows_autostart_for_value(&test_val).as_deref(),
            Some("\"C:\\Program Files\\VMware RemoteApp\\vmware-remoteapp.exe\" --autostart")
        );

        sync_windows_autostart_for_value(&test_val, false, &exe).expect("删除自启测试键应成功");
        assert!(read_windows_autostart_for_value(&test_val).is_none());
        // 幂等删除不存在的键也应成功
        sync_windows_autostart_for_value(&test_val, false, &exe).expect("重复删除应幂等成功");
    }

    #[test]
    fn test_decode_windows_bytes_gbk_and_empty() {
        assert_eq!(decode_windows_bytes(&[]), "");
        // GBK 编码 "你好" = [0xC4, 0xE3, 0xBA, 0xC3]（非合法 UTF-8，在中文 Windows 下可正常按 CP_ACP 解码，其他代码页亦不崩溃）
        let gbk_bytes = [0xC4u8, 0xE3, 0xBA, 0xC3];
        let decoded = decode_windows_bytes(&gbk_bytes);
        assert!(!decoded.is_empty());
        // 非法孤立字节序列也应安全回退不 panic
        let broken = [0xFFu8, 0xFE, 0xD8];
        let _ = decode_windows_bytes(&broken);
    }

    #[test]
    fn test_cloak_state_machine_and_filter_pattern() {
        assert!(should_keep_cloaked(true, 2, Duration::from_millis(10)));
        assert!(!should_keep_cloaked(false, 2, Duration::from_millis(10)));
        assert!(!should_keep_cloaked(true, 0, Duration::from_millis(10)));
        assert!(!should_keep_cloaked(
            true,
            2,
            Duration::from_millis(CLOAK_TIMEOUT_MS)
        ));

        assert_eq!(
            build_dialog_filter_pattern(&["png", ".jpg", "*.ico", ""]),
            "*.png;*.jpg;*.ico"
        );
        assert_eq!(build_dialog_filter_pattern(&[]), "*.*");
    }

    #[test]
    fn test_com_file_open_dialog_creation_and_config() {
        // 无弹窗实测 COM IFileOpenDialog 创建、SetTitle、SetFileTypes、Get/SetOptions 与 Release
        let created =
            create_configured_file_open_dialog("测试选择框", "VMware 虚拟机", &["vmx", "exe"]);
        assert!(created.is_some(), "Windows COM IFileOpenDialog 初始化应成功");
        drop(created);
    }

    #[test]
    fn test_build_explorer_select_args() {
        let p = PathBuf::from(r"D:\My VMs\测试机\pc01.vmx");
        assert_eq!(
            build_explorer_select_args(&p, true, true).unwrap(),
            r#"/select,"D:\My VMs\测试机\pc01.vmx""#
        );
        assert_eq!(
            build_explorer_select_args(&p, false, true).unwrap(),
            r#""D:\My VMs\测试机""#
        );
        assert!(build_explorer_select_args(&p, false, false).is_err());
        assert!(build_explorer_select_args(Path::new(""), true, true).is_err());
    }

    #[test]
    fn test_hidden_repaint_guard_and_thread_cpu_query() {
        assert!(should_request_repaint_for_window(true, true, false));
        assert!(!should_request_repaint_for_window(false, true, false));
        assert!(!should_request_repaint_for_window(true, false, false));
        assert!(!should_request_repaint_for_window(true, true, true));

        assert_eq!(query_thread_cpu_time_100ns(0), None);
        let handle = duplicate_current_thread_query_handle();
        assert_ne!(handle, 0, "复制当前线程查询句柄应成功");
        let t1 = query_thread_cpu_time_100ns(handle).expect("应能读取当前线程 CPU 时间");
        let t2 = query_thread_cpu_time_100ns(handle).expect("重复读取应成功且单调不减");
        assert!(t2 >= t1);
        close_handle_raw(handle);
    }
}
