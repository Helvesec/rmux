"""Private installed-migration endpoints compatible with the v8/v9 Windows CLI."""
import os
import re
import uuid


def migration_endpoint(output, index):
    if os.name == "nt":
        sid, integrity_sid = windows_token_sids()
        if not re.fullmatch(r"S-1-(?:[0-9]+-)*[0-9]+", sid or ""):
            raise ValueError("unexpected current token SID")
        match = re.fullmatch(r"S-1-16-([0-9]+)", integrity_sid or "")
        if not match:
            raise ValueError("unexpected mandatory integrity SID")
        rid = int(match[1])
        # Match rmux-ipc endpoint.rs, including medium-plus and protected RIDs.
        integrity = ("untrusted" if rid < 0x1000 else "low" if rid < 0x2000 else
                     "medium" if rid < 0x3000 else "high" if rid < 0x4000 else "system")
        return rf"\\.\pipe\rmux-{sid}-il-{integrity}-migration-{uuid.uuid4().hex}"
    endpoint = str(output / f"s{index}")
    if len(os.fsencode(endpoint)) >= 104:
        raise ValueError("private output is too long for a Unix socket")
    return endpoint


def windows_token_sids():
    """Read TokenUser and TokenIntegrityLevel from the current process token."""
    import ctypes
    from ctypes import wintypes
    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    advapi = ctypes.WinDLL("advapi32", use_last_error=True)
    kernel.GetCurrentProcess.restype = wintypes.HANDLE
    kernel.CloseHandle.argtypes = [wintypes.HANDLE]
    kernel.CloseHandle.restype = wintypes.BOOL
    kernel.LocalFree.argtypes = [ctypes.c_void_p]
    kernel.LocalFree.restype = ctypes.c_void_p
    advapi.OpenProcessToken.argtypes = [wintypes.HANDLE, wintypes.DWORD, ctypes.POINTER(wintypes.HANDLE)]
    advapi.OpenProcessToken.restype = wintypes.BOOL
    advapi.GetTokenInformation.argtypes = [wintypes.HANDLE, ctypes.c_int, ctypes.c_void_p,
                                           wintypes.DWORD, ctypes.POINTER(wintypes.DWORD)]
    advapi.GetTokenInformation.restype = wintypes.BOOL
    advapi.ConvertSidToStringSidW.argtypes = [ctypes.c_void_p, ctypes.POINTER(wintypes.LPWSTR)]
    advapi.ConvertSidToStringSidW.restype = wintypes.BOOL
    token = wintypes.HANDLE()
    if not advapi.OpenProcessToken(kernel.GetCurrentProcess(), 0x0008, ctypes.byref(token)):
        raise ctypes.WinError(ctypes.get_last_error())

    def sid_string(information_class):
        size = wintypes.DWORD()
        advapi.GetTokenInformation(token, information_class, None, 0, ctypes.byref(size))
        if not ctypes.sizeof(ctypes.c_void_p) <= size.value <= 65536:
            raise ValueError("invalid token information size")
        storage = ctypes.create_string_buffer(size.value)
        if not advapi.GetTokenInformation(token, information_class, storage, size, ctypes.byref(size)):
            raise ctypes.WinError(ctypes.get_last_error())
        sid = ctypes.cast(storage, ctypes.POINTER(ctypes.c_void_p))[0]
        text = wintypes.LPWSTR()
        if not sid or not advapi.ConvertSidToStringSidW(sid, ctypes.byref(text)):
            raise ctypes.WinError(ctypes.get_last_error())
        try:
            return text.value
        finally:
            kernel.LocalFree(ctypes.cast(text, ctypes.c_void_p))

    try:
        sid = sid_string(1)  # TokenUser
        integrity_sid = sid_string(25)  # TokenIntegrityLevel
    finally:
        kernel.CloseHandle(token)
    return sid, integrity_sid
