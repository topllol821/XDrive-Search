"""Compare real Python v1.3 Indexer against Rust CLI on generated files only."""
import argparse
import importlib.util
import json
import os
from pathlib import Path
import platform
import sqlite3
import statistics
import subprocess
import sys
import tempfile
import time

def invoke(exe, *args):
    p = subprocess.run([str(exe), *map(str, args)], capture_output=True, check=True, text=True, encoding="utf-8")
    return json.loads(p.stdout)

def load_baseline(source, workspace):
    # Must establish isolation BEFORE import; production module creates DB_DIR immediately.
    db_dir = workspace / "python-db"
    db_dir.mkdir()
    os.environ["XDRIVE_SEARCH_DB_DIR"] = str(db_dir)
    os.environ["XDRIVE_SEARCH_ROOT"] = str(workspace / "files")
    spec = importlib.util.spec_from_file_location("xdrive_baseline", source)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod.Indexer(db_dir / "index.db")

def fixture(root, n):
    extensions = (".sldprt", ".SLDASM", ".dwg", ".pdf", ".step", ".xlsx")
    stamp = 1700000000
    for i in range(n):
        folder = root / f"folder{i % 100:03d}"
        folder.mkdir(exist_ok=True)
        p = folder / f"減速機 gear {i}{extensions[i % len(extensions)]}"
        p.write_bytes(b"x" * (1 + i % 256))
        os.utime(p, (stamp, stamp))
    (root / "減速機_%_100.pdf").write_bytes(b"pdf")
    (root / "ignore.tmp").write_text("excluded")
    (root / ".hidden").mkdir()
    (root / ".hidden" / "skip.pdf").write_text("excluded")

def normalized_path(p):
    # Normalize real paths too: Windows TEMP can use an 8.3 short component,
    # whereas Rust canonicalize returns the long path with an extended prefix.
    # Normalization is outside measured query timing.
    p = os.path.realpath(p)
    if p.startswith("\\\\?\\UNC\\"):
        p = "\\\\" + p[8:]
    elif p.startswith("\\\\?\\"):
        p = p[4:]
    return os.path.normcase(os.path.normpath(p))

def norm_python(row):
    return (row[0], normalized_path(row[1]), normalized_path(row[2]), row[3], row[4])

def norm_rust(row):
    return (row["name"], normalized_path(row["path"]), normalized_path(row["dir"]), row["ext"], row["size"])

def timed_python_scan(indexer, root, incremental):
    t = time.perf_counter()
    if not indexer.build_index(root, incremental=incremental):
        raise RuntimeError(f"Python indexing failed: {list(indexer.progress_q.queue)[-1:]}")
    return time.perf_counter() - t

def main():
    p = argparse.ArgumentParser()
    p.add_argument("--exe", required=True, type=Path)
    p.add_argument("--baseline", default=Path(__file__).resolve().parents[1] / "XDriveSearch.py", type=Path)
    p.add_argument("--fixture-size", default=10000, type=int)
    p.add_argument("--runs", default=3, type=int)
    p.add_argument("--output", type=Path)
    args = p.parse_args()
    if not 100 <= args.fixture_size <= 100000 or not 1 <= args.runs <= 20:
        p.error("fixture-size must be 100–100000; runs 1–20")
    exe, source = args.exe.resolve(), args.baseline.resolve()
    with tempfile.TemporaryDirectory(prefix="xdrive-rust-benchmark-") as tmp:
        work = Path(tmp) / "isolated"
        init = invoke(exe, "init", work)
        root = work / "files"
        fixture(root, args.fixture_size)
        indexer = load_baseline(source, work)
        if not indexer.fts_enabled: raise RuntimeError("Baseline SQLite FTS5 trigram is unavailable")
        timings = {}
        for phase in ("full", "unchanged"):
            ps, rs = [], []
            for i in range(args.runs):
                def py():
                    ps.append(timed_python_scan(indexer,root,phase=="unchanged"))
                    assert indexer.stats()[0] == args.fixture_size+1, "Python index count mismatch"
                def rust():
                    result=invoke(exe,"scan",work,*(["--full"] if phase=="full" else []))
                    assert result["stats"]["files"]==args.fixture_size+1, result
                    if phase=="unchanged":
                        assert all(result["stats"][k]==0 for k in ("added","updated","removed")),result
                    rs.append(result["seconds"])
                if i%2: rust(); py()
                else: py(); rust()
            timings[phase]={"python_seconds":ps,"rust_seconds":rs,"python_median_s":statistics.median(ps),"rust_median_s":statistics.median(rs)}
        cases=[
          ("減速機 gear 19","全部",{}),
          ("gear 1?","3D圖",{}),
          ("_%_","PDF",{}),
          ("GEAR","2D圖",{"size_from":20,"size_to":45}),
          ("gear","全部",{"date_from":1700000000,"date_to":1700000000}),
        ]
        def compare_queries():
            data=[]
            for keyword,category,filters in cases:
                kw=dict(category=category,limit=8000,sort_col="name",descending=False,**filters)
                cli=["--category",category,"--sort","name","--asc","--repeat","10"]
                for k,v in filters.items():cli += ["--"+k.replace("_","-"),str(v)]
                times=[]
                for _ in range(10):
                    t=time.perf_counter();pr=indexer.search(keyword,**kw);times.append(time.perf_counter()-t)
                rr=invoke(exe,"search",work,keyword,*cli)
                pn=[norm_python(r) for r in pr]; rn=[norm_rust(r) for r in rr["rows"]]
                if pn != rn:
                    from itertools import zip_longest
                    first=next((i,a,b) for i,(a,b) in enumerate(zip_longest(pn,rn)) if a!=b)
                    raise AssertionError((keyword,category,len(pn),len(rn),"same unordered set",set(pn)==set(rn),"first mismatch",first))
                data.append({"query":keyword,"category":category,"filters":filters,"count":len(pr),"python_median_s":statistics.median(times),"rust_median_s":statistics.median(rr["seconds"]),"python_seconds":times,"rust_seconds":rr["seconds"]})
            return data
        query_before=compare_queries()
        # Mutation is confined to synthetic temporary fixture.
        (root/"folder000"/"減速機 gear 0.sldprt").write_bytes(b"changed")
        (root/"folder001"/"減速機 gear 1.SLDASM").unlink()
        (root/"new.dwg").write_bytes(b"new")
        py_changed=timed_python_scan(indexer,root,True)
        changed=invoke(exe,"scan",work)
        assert [changed["stats"][k] for k in ("added","updated","removed")]==[1,1,1],changed
        query_after=compare_queries()
        # Full comparison, including mutations (not only queries that happen to match changes).
        # 10k exceeds limit; explicitly compare changed paths by targeted queries.
        for keyword in ("gear 0.sldprt","gear 1.sldasm","new.dwg"):
            pr=indexer.search(keyword,sort_col="name",descending=False,limit=8000)
            rr=invoke(exe,"search",work,keyword,"--sort","name","--asc")
            assert [norm_python(r) for r in pr]==[norm_rust(r) for r in rr["rows"]]
        report={"status":"PASS","scope":"generated local files, core only","environment":{"platform":platform.platform(),"processor":platform.processor(),"python":sys.version,"python_sqlite":sqlite3.sqlite_version,"rust_sqlite":init["sqlite_version"]},"fixture_size":args.fixture_size+1,"runs":args.runs,"timings":timings,"query_before":query_before,"query_after":query_after,"mutation":{"python_seconds":py_changed,"rust":changed},"rust_cli_bytes":exe.stat().st_size,"limitations":["No production SMB, GUI, thumbnail, startup, memory or equal-feature EXE comparison","Cache not flushed; alternating index phase order","Rows checked in sorted order except mtime value (platform precision may differ)"]}
        output=json.dumps(report,ensure_ascii=False,indent=2)
        if args.output:args.output.write_text(output,encoding="utf-8")
        print(output)
if __name__=="__main__":main()
