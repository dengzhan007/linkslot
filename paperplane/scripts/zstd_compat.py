#!/usr/bin/env python3
"""Minimal `compression.zstd` compatibility layer backed by `libzstd.so.1` via ctypes.

Why this exists:
  PaperPlane's `tools/make_update.py` (vendored unmodified in
  `paperplane/vendor/ppupdate/make_update.py`) uses Python 3.14's
  `from compression import zstd` in `compress()` and `verify()`.
  Our x86_64 packaging container has Python 3.12 + system `libzstd.so.1` (1.5.7).

  Installing `install()` into `sys.modules` lets the vendored `make_update.py` run
  byte-for-byte unmodified on Python 3.12 while using real libzstd C compression
  (native C speed, deterministic, window log <= 26 as enforced by make_update).

Only the surface `make_update.py` touches is implemented:
  - `CompressionParameter` constants (zstd public `ZSTD_cParameter` ABI values)
  - `ZstdCompressor(options=...)` + `set_pledged_input_size()` + `compress()`
    + `flush(FLUSH_FRAME)` producing ONE zstd frame
  - `ZstdDecompressor().decompress(payload, max_length=...)` + `.eof` + `.unused_data`
"""

from __future__ import annotations

import ctypes
import ctypes.util
import sys
import types

# Public ZSTD_cParameter enum values from zstd/zstd.h (stable ABI since zstd 1.4).
_ZSTD_C_COMPRESSION_LEVEL = 100
_ZSTD_C_WINDOW_LOG = 101
_ZSTD_C_ENABLE_LONG_DISTANCE_MATCHING = 160
_ZSTD_C_CONTENT_SIZE_FLAG = 200
_ZSTD_C_CHECKSUM_FLAG = 201

# ZSTD_EndDirective values from zstd.h.
_ZSTD_E_CONTINUE = 0
_ZSTD_E_FLUSH = 1
_ZSTD_E_END = 2


class _InBuffer(ctypes.Structure):
    _fields_ = [
        ("src", ctypes.c_void_p),
        ("size", ctypes.c_size_t),
        ("pos", ctypes.c_size_t),
    ]


class _OutBuffer(ctypes.Structure):
    _fields_ = [
        ("dst", ctypes.c_void_p),
        ("size", ctypes.c_size_t),
        ("pos", ctypes.c_size_t),
    ]


def _load_libzstd():
    errors = []
    candidates = ["libzstd.so.1", "libzstd.so"]
    found = ctypes.util.find_library("zstd")
    if found:
        candidates.append(found)
    for name in candidates:
        try:
            lib = ctypes.CDLL(name)
            break
        except OSError as exc:
            errors.append(f"{name}: {exc}")
    else:
        raise RuntimeError("cannot load libzstd: " + "; ".join(errors))

    lib.ZSTD_createCCtx.restype = ctypes.c_void_p
    lib.ZSTD_createCCtx.argtypes = []
    lib.ZSTD_freeCCtx.restype = ctypes.c_size_t
    lib.ZSTD_freeCCtx.argtypes = [ctypes.c_void_p]
    lib.ZSTD_CCtx_setParameter.restype = ctypes.c_size_t
    lib.ZSTD_CCtx_setParameter.argtypes = [ctypes.c_void_p, ctypes.c_int, ctypes.c_int]
    lib.ZSTD_CCtx_setPledgedSrcSize.restype = ctypes.c_size_t
    lib.ZSTD_CCtx_setPledgedSrcSize.argtypes = [ctypes.c_void_p, ctypes.c_ulonglong]
    lib.ZSTD_CStreamOutSize.restype = ctypes.c_size_t
    lib.ZSTD_CStreamOutSize.argtypes = []
    lib.ZSTD_compressStream2.restype = ctypes.c_size_t
    lib.ZSTD_compressStream2.argtypes = [
        ctypes.c_void_p,
        ctypes.POINTER(_OutBuffer),
        ctypes.POINTER(_InBuffer),
        ctypes.c_int,
    ]

    lib.ZSTD_createDCtx.restype = ctypes.c_void_p
    lib.ZSTD_createDCtx.argtypes = []
    lib.ZSTD_freeDCtx.restype = ctypes.c_size_t
    lib.ZSTD_freeDCtx.argtypes = [ctypes.c_void_p]
    lib.ZSTD_DStreamOutSize.restype = ctypes.c_size_t
    lib.ZSTD_DStreamOutSize.argtypes = []
    lib.ZSTD_decompressStream.restype = ctypes.c_size_t
    lib.ZSTD_decompressStream.argtypes = [
        ctypes.c_void_p,
        ctypes.POINTER(_OutBuffer),
        ctypes.POINTER(_InBuffer),
    ]

    lib.ZSTD_isError.restype = ctypes.c_uint
    lib.ZSTD_isError.argtypes = [ctypes.c_size_t]
    lib.ZSTD_getErrorName.restype = ctypes.c_char_p
    lib.ZSTD_getErrorName.argtypes = [ctypes.c_size_t]
    return lib


_LIB = None


def _lib():
    global _LIB
    if _LIB is None:
        _LIB = _load_libzstd()
    return _LIB


def _check(code: int) -> int:
    lib = _lib()
    if lib.ZSTD_isError(code):
        msg = lib.ZSTD_getErrorName(code).decode("utf-8", "replace")
        raise RuntimeError(f"zstd error: {msg}")
    return int(code)


class CompressionParameter:
    compression_level = _ZSTD_C_COMPRESSION_LEVEL
    window_log = _ZSTD_C_WINDOW_LOG
    enable_long_distance_matching = _ZSTD_C_ENABLE_LONG_DISTANCE_MATCHING
    content_size_flag = _ZSTD_C_CONTENT_SIZE_FLAG
    checksum_flag = _ZSTD_C_CHECKSUM_FLAG


class ZstdCompressor:
    FLUSH_BLOCK = _ZSTD_E_FLUSH
    FLUSH_FRAME = _ZSTD_E_END

    def __init__(self, level=None, options=None, *, zstd_dict=None, **kwargs):
        if zstd_dict is not None or kwargs:
            raise RuntimeError("zstd_compat ZstdCompressor: unsupported kwargs/dict")
        self._ctx = _lib().ZSTD_createCCtx()
        if not self._ctx:
            raise RuntimeError("ZSTD_createCCtx failed")
        try:
            if level is not None:
                self._set_param(_ZSTD_C_COMPRESSION_LEVEL, int(level))
            if options:
                for key, value in options.items():
                    # Options may use CompressionParameter ints directly.
                    self._set_param(int(key), int(value))
        except BaseException:
            self.close()
            raise

    def _set_param(self, param: int, value: int) -> None:
        _check(_lib().ZSTD_CCtx_setParameter(self._ctx, param, value))

    def set_pledged_input_size(self, size) -> None:
        if size is None:
            return
        _check(_lib().ZSTD_CCtx_setPledgedSrcSize(self._ctx, int(size)))

    def compress(self, data) -> bytes:
        buf = data.tobytes() if isinstance(data, memoryview) else bytes(data)
        if not buf:
            return b""
        n = len(buf)
        in_arr = (ctypes.c_char * n).from_buffer_copy(buf)
        in_buf = _InBuffer(ctypes.cast(in_arr, ctypes.c_void_p), n, 0)
        out_cap = max(int(_lib().ZSTD_CStreamOutSize()), 1 << 20)
        out_arr = ctypes.create_string_buffer(out_cap)
        chunks = []
        while in_buf.pos < in_buf.size:
            out_buf = _OutBuffer(ctypes.cast(out_arr, ctypes.c_void_p), out_cap, 0)
            _check(
                _lib().ZSTD_compressStream2(
                    self._ctx, ctypes.byref(out_buf), ctypes.byref(in_buf), _ZSTD_E_CONTINUE
                )
            )
            if out_buf.pos:
                chunks.append(ctypes.string_at(out_arr, out_buf.pos))
        return b"".join(chunks)

    def flush(self, mode=FLUSH_FRAME) -> bytes:
        directive = _ZSTD_E_END if mode == self.FLUSH_FRAME else _ZSTD_E_FLUSH
        out_cap = max(int(_lib().ZSTD_CStreamOutSize()), 1 << 20)
        out_arr = ctypes.create_string_buffer(out_cap)
        dummy = (ctypes.c_char * 1)()
        chunks = []
        while True:
            in_buf = _InBuffer(ctypes.cast(dummy, ctypes.c_void_p), 0, 0)
            out_buf = _OutBuffer(ctypes.cast(out_arr, ctypes.c_void_p), out_cap, 0)
            remaining = _check(
                _lib().ZSTD_compressStream2(
                    self._ctx, ctypes.byref(out_buf), ctypes.byref(in_buf), directive
                )
            )
            if out_buf.pos:
                chunks.append(ctypes.string_at(out_arr, out_buf.pos))
            if remaining == 0:
                break
        return b"".join(chunks)

    def close(self) -> None:
        ctx = getattr(self, "_ctx", None)
        if ctx:
            _lib().ZSTD_freeCCtx(ctx)
            self._ctx = None

    def __del__(self):
        try:
            self.close()
        except Exception:
            pass


class ZstdDecompressor:
    def __init__(self):
        self._dctx = _lib().ZSTD_createDCtx()
        if not self._dctx:
            raise RuntimeError("ZSTD_createDCtx failed")
        self.eof = False
        self.unused_data = b""

    def decompress(self, data, max_length=-1, zstd_dict=None) -> bytes:
        if zstd_dict is not None:
            raise RuntimeError("zstd_compat ZstdDecompressor: dict not supported")
        buf = data.tobytes() if isinstance(data, memoryview) else bytes(data)
        n = len(buf)
        in_arr = (ctypes.c_char * max(n, 1)).from_buffer_copy(buf)
        in_buf = _InBuffer(ctypes.cast(in_arr, ctypes.c_void_p), n, 0)
        out_cap = max(int(_lib().ZSTD_DStreamOutSize()), 1 << 18)
        out_arr = ctypes.create_string_buffer(out_cap)
        acc = bytearray()
        while in_buf.pos < in_buf.size:
            prev_in = in_buf.pos
            out_buf = _OutBuffer(ctypes.cast(out_arr, ctypes.c_void_p), out_cap, 0)
            ret = _check(
                _lib().ZSTD_decompressStream(self._dctx, ctypes.byref(out_buf), ctypes.byref(in_buf))
            )
            if out_buf.pos:
                acc.extend(ctypes.string_at(out_arr, out_buf.pos))
            if ret == 0:
                self.eof = True
                self.unused_data = buf[in_buf.pos:]
                break
            if max_length is not None and int(max_length) > 0 and len(acc) >= int(max_length):
                acc = acc[: int(max_length)]
                self.unused_data = buf[in_buf.pos:]
                break
            if in_buf.pos == prev_in and out_buf.pos == 0:
                break
        return bytes(acc)

    def close(self) -> None:
        dctx = getattr(self, "_dctx", None)
        if dctx:
            _lib().ZSTD_freeDCtx(dctx)
            self._dctx = None

    def __del__(self):
        try:
            self.close()
        except Exception:
            pass


def install() -> types.ModuleType:
    """Register `compression` and `compression.zstd` in sys.modules (if missing) and return it."""
    try:
        import compression.zstd as real_zstd  # type: ignore

        return real_zstd
    except ImportError:
        pass

    compression_mod = sys.modules.get("compression")
    if compression_mod is None:
        compression_mod = types.ModuleType("compression")
        compression_mod.__path__ = []  # mark as package so `from compression import zstd` works
        sys.modules["compression"] = compression_mod

    zstd_mod = types.ModuleType("compression.zstd")
    zstd_mod.CompressionParameter = CompressionParameter
    zstd_mod.ZstdCompressor = ZstdCompressor
    zstd_mod.ZstdDecompressor = ZstdDecompressor
    compression_mod.zstd = zstd_mod
    sys.modules["compression.zstd"] = zstd_mod
    return zstd_mod


if __name__ == "__main__":
    install()
    from compression import zstd  # type: ignore

    sample = (b"linkSlot OS zstd compatibility self-test\x00\xff" * 4096) + bytes(range(256)) * 200
    c = zstd.ZstdCompressor(
        options={
            CompressionParameter.compression_level: 19,
            CompressionParameter.window_log: 21,
            CompressionParameter.checksum_flag: 1,
            CompressionParameter.content_size_flag: 1,
        }
    )
    c.set_pledged_input_size(len(sample))
    frame = c.compress(memoryview(sample)[:len(sample) // 2]) + c.compress(
        memoryview(sample)[len(sample) // 2 :]
    ) + c.flush(zstd.ZstdCompressor.FLUSH_FRAME)
    d = zstd.ZstdDecompressor()
    back = d.decompress(frame, max_length=len(sample) + 1)
    assert back == sample, (len(back), len(sample))
    assert d.eof and not d.unused_data, (d.eof, len(d.unused_data))
    print(f"zstd_compat self-test OK: {len(sample)} -> {len(frame)} bytes, one frame, round-trip verified")
