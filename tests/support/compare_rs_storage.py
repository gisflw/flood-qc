#!/usr/bin/env python3
"""Independent, explicit RS storage qualification; never an application reader.

Requires NumPy and system netCDF-C. Compares complete engine bytes and decoded
variable type, shape and bits. Attributes are validated by the Rust artifact
checks; differing storage/provenance attributes are intentionally not compared.
"""
import argparse
import ctypes as C
import ctypes.util
import hashlib
import json
import math
from pathlib import Path

import numpy as np

LIB = C.CDLL(ctypes.util.find_library("netcdf"))
LIB.nc_strerror.restype = C.c_char_p
LIB.nc_inq_libvers.restype = C.c_char_p
TYPES = {1: "i1", 2: "u1", 3: "i2", 4: "i4", 5: "f4", 6: "f8",
         7: "u1", 8: "u2", 9: "u4", 10: "i8", 11: "u8"}


def check(code):
    if code:
        raise RuntimeError(LIB.nc_strerror(code).decode())


def read(path):
    handle = C.c_int()
    check(LIB.nc_open(str(path).encode(), 0, C.byref(handle)))
    result = {}
    try:
        count = C.c_int()
        check(LIB.nc_inq_nvars(handle, C.byref(count)))
        for variable in range(count.value):
            name, kind, rank = C.create_string_buffer(257), C.c_int(), C.c_int()
            dims, attrs = (C.c_int * 1024)(), C.c_int()
            check(LIB.nc_inq_var(handle, variable, name, C.byref(kind),
                                C.byref(rank), dims, C.byref(attrs)))
            shape = []
            for dim in dims[:rank.value]:
                size = C.c_size_t()
                check(LIB.nc_inq_dimlen(handle, dim, C.byref(size)))
                shape.append(size.value)
            if kind.value == 12:
                length = math.prod(shape)
                values = (C.c_char_p * length)()
                check(LIB.nc_get_var_string(handle, variable, values))
                value = list(values)
                check(LIB.nc_free_string(C.c_size_t(length), values))
            else:
                value = np.empty(shape or (), dtype=TYPES[kind.value])
                check(LIB.nc_get_var(handle, variable, C.c_void_p(value.ctypes.data)))
            result[name.value.decode()] = kind.value, shape, value
    finally:
        check(LIB.nc_close(handle))
    return result


def compare(baseline, candidate, repeat):
    rows = []
    scenarios = ["zero", "ecmwf-raw", "noaa-raw"]
    run = Path("results/20260720-00")
    streams = []
    for scenario in scenarios:
        for filename in ["QTUDO_Inercial_Atual.MGB", "QTUDO_Inercial_Prev.MGB",
                         "YTUDO.MGB", "YTUDO_prev.MGB"]:
            relative = run / "scenarios" / scenario / "Output" / filename
            original = (baseline / relative).read_bytes()
            assert original == (candidate / relative).read_bytes(), relative
            assert original == (repeat / relative).read_bytes(), relative
            streams.append({"file": str(relative), "bytes": len(original),
                            "sha256": hashlib.sha256(original).hexdigest()})
    products = [run / "results" / scenario / filename for scenario in scenarios
                for filename in ["basin.nc", "station.nc", "flood_source.nc"]]
    prepared = sorted(p.relative_to(baseline) for p in (baseline / "prepared").rglob("*.nc"))
    assert prepared == sorted(p.relative_to(candidate) for p in (candidate / "prepared").rglob("*.nc"))
    for relative in products + prepared:
        original, updated = read(baseline / relative), read(candidate / relative)
        repeated = read(repeat / relative) if relative in products else updated
        assert original.keys() == updated.keys() == repeated.keys(), relative
        for name, (kind, shape, value) in original.items():
            other, again = updated[name], repeated[name]
            assert (kind, shape) == other[:2] == again[:2], (relative, name)
            encode = lambda v: json.dumps([s.hex() for s in v]).encode() if isinstance(v, list) else v.tobytes()
            raw = encode(value)
            assert raw == encode(other[2]) == encode(again[2]), (relative, name)
            rows.append({"file": str(relative), "variable": name, "type": kind,
                         "shape": shape, "sha256": hashlib.sha256(raw).hexdigest()})
    return {"decoder": LIB.nc_inq_libvers().decode(), "numpy": np.__version__,
            "streams": streams, "netcdf_files": len(products + prepared),
            "variables": rows, "all_exact": True}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for argument in ["baseline", "candidate", "repeat", "output"]:
        parser.add_argument("--" + argument, type=Path, required=True)
    args = parser.parse_args()
    report = compare(args.baseline, args.candidate, args.repeat)
    args.output.write_text(json.dumps(report, indent=2) + "\n")
    print(f"Exact: {len(report['streams'])} complete engine streams; "
          f"{len(report['variables'])} variables across {report['netcdf_files']} NetCDF files")


if __name__ == "__main__":
    main()
