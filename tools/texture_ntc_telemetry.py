#!/usr/bin/env python3
"""Record card-wide NVIDIA GPU usage for an NTC experiment.

PCIe throughput is the GPU driver's rolling estimate and includes all
processes. This does not attribute traffic to Vodka or measure per-texture
transfers. Rows are flushed so an interrupted game leaves usable data.
"""
import argparse
import csv
import ctypes
import os
import time
from datetime import datetime, timezone
from pathlib import Path


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--output', type=Path, required=True)
    p.add_argument('--parent', type=int, required=True)
    p.add_argument('--gpu-index', type=int, default=0)
    args = p.parse_args()
    if os.name != 'nt':
        p.error('Windows is required')
    from ctypes import wintypes
    class Memory(ctypes.Structure):
        _fields_ = [('total', ctypes.c_ulonglong), ('free', ctypes.c_ulonglong), ('used', ctypes.c_ulonglong)]
    class Util(ctypes.Structure):
        _fields_ = [('gpu', wintypes.UINT), ('memory', wintypes.UINT)]
    nvml = ctypes.WinDLL('nvml.dll')
    nvml.nvmlInit_v2.restype = ctypes.c_int
    nvml.nvmlDeviceGetHandleByIndex_v2.argtypes = [wintypes.UINT, ctypes.POINTER(ctypes.c_void_p)]
    nvml.nvmlDeviceGetMemoryInfo.argtypes = [ctypes.c_void_p, ctypes.POINTER(Memory)]
    nvml.nvmlDeviceGetUtilizationRates.argtypes = [ctypes.c_void_p, ctypes.POINTER(Util)]
    nvml.nvmlDeviceGetPcieThroughput.argtypes = [ctypes.c_void_p, ctypes.c_int, ctypes.POINTER(wintypes.UINT)]
    device = ctypes.c_void_p()
    if nvml.nvmlInit_v2() or nvml.nvmlDeviceGetHandleByIndex_v2(args.gpu_index, ctypes.byref(device)):
        raise RuntimeError('NVML initialization or GPU selection failed')
    kernel = ctypes.WinDLL('kernel32', use_last_error=True)
    kernel.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
    kernel.OpenProcess.restype = wintypes.HANDLE
    kernel.GetExitCodeProcess.argtypes = [wintypes.HANDLE, ctypes.POINTER(wintypes.DWORD)]
    kernel.CloseHandle.argtypes = [wintypes.HANDLE]
    parent = kernel.OpenProcess(0x1000, False, args.parent)
    if not parent:
        raise ctypes.WinError(ctypes.get_last_error())
    args.output.parent.mkdir(parents=True, exist_ok=True)
    try:
        with args.output.open('w', newline='', encoding='utf-8') as file:
            writer = csv.writer(file)
            writer.writerow(['utc', 'gpu_util_percent', 'vram_used_bytes', 'pcie_gpu_to_host_kib_s', 'pcie_host_to_gpu_kib_s'])
            while True:
                code = wintypes.DWORD()
                if not kernel.GetExitCodeProcess(parent, ctypes.byref(code)) or code.value != 259:
                    break
                util, mem = Util(), Memory()
                tx, rx = wintypes.UINT(), wintypes.UINT()
                def value(status, number):
                    return number if status == 0 else ''
                gpu = value(nvml.nvmlDeviceGetUtilizationRates(device, ctypes.byref(util)), util.gpu)
                used = value(nvml.nvmlDeviceGetMemoryInfo(device, ctypes.byref(mem)), mem.used)
                # NVML enum 0 = transmit from GPU, 1 = receive by GPU.
                tx_status = nvml.nvmlDeviceGetPcieThroughput(device, 0, ctypes.byref(tx))
                rx_status = nvml.nvmlDeviceGetPcieThroughput(device, 1, ctypes.byref(rx))
                writer.writerow([datetime.now(timezone.utc).isoformat(), gpu, used,
                                 value(tx_status, tx.value), value(rx_status, rx.value)])
                file.flush()
                time.sleep(1)
    finally:
        kernel.CloseHandle(parent)
        nvml.nvmlShutdown()


if __name__ == '__main__':
    main()
