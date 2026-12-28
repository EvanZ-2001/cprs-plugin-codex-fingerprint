"""核对 CLI 的来源，以及本次构建的安装包、可执行文件与前端资源。"""

import argparse
import hashlib
import json
from pathlib import Path
import re
import tarfile
import tomllib

ROOT = Path(__file__).resolve().parents[1]
PLATFORMS = {
    "x86_64-unknown-linux-gnu": ("linux", "x86_64"),
    "aarch64-unknown-linux-gnu": ("linux", "aarch64"),
    "aarch64-apple-darwin": ("macos", "aarch64"),
}


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def verify_sources(manifest):
    cargo = tomllib.loads((ROOT / "backend/Cargo.toml").read_text())
    lock = tomllib.loads((ROOT / "backend/Cargo.lock").read_text())
    sdk = cargo["dependencies"]["gateway-plugin-sdk"]
    repo = "https://github.com/zyycn/codex-proxy-rs.git"
    rev = sdk["rev"]
    require(re.fullmatch("[a-f0-9]{40}", rev), "SDK 必须指定完整提交")
    sources = [p["source"] for p in lock["package"] if p["name"] == "gateway-plugin-sdk"]
    require(sdk["git"] == repo and sources == [f"git+{repo}?rev={rev}#{rev}"],
            "SDK 仓库或锁文件提交不一致")
    name = cargo["package"]["name"]
    versions = [p["version"] for p in lock["package"] if p["name"] == name]
    frontend = json.loads((ROOT / "frontend/package.json").read_text())
    version = manifest["version"]
    require(versions == [version] and cargo["package"]["version"] == frontend["version"] == version,
            "插件版本不一致")
    return rev


def verify_package(manifest, directory, target):
    version = manifest["version"]
    filename = f"evanz-2001.codex-fingerprint-{version}-{target}.tar.gz"
    archive = directory / filename
    checksum = (directory / (filename + ".sha256")).read_text().split()
    require(checksum == [hashlib.sha256(archive.read_bytes()).hexdigest(), filename],
            "安装包摘要不一致")
    binary = ROOT / "backend/target" / target / "release/cprs-plugin-codex-fingerprint"
    expected = {"bin/plugin": binary}
    for resource in manifest["resources"]:
        expected[resource] = ROOT / "frontend/dist" / Path(resource).relative_to("web")
    with tarfile.open(archive, "r:gz") as contents:
        require(sorted(contents.getnames()) == sorted([*expected, "plugin.json"])
                and all(entry.isfile() for entry in contents), "安装包文件不匹配")
        require(contents.getmember("bin/plugin").mode & 0o111, "插件缺少执行权限")
        meta = json.load(contents.extractfile("plugin.json"))
        require(meta["publisher"] == "evanz-2001" and meta["name"] == "codex-fingerprint",
                "插件身份不一致")
        for field, value in manifest.items():
            if field != "contributes":
                require(meta[field] == value, f"清单字段不一致：{field}")
        capabilities = {key: spec["version"] for key, spec in meta["contributes"].items()}
        require(capabilities == {"management": 2, "maintenance": 1}, "插件能力或版本不符")
        package = meta["package"]
        require(package["protocolVersion"] == 9, "必须使用 RPC v9 打包器")
        os_name, arch = PLATFORMS[target]
        require(package["target"] == {"os": os_name, "architecture": arch}, "目标平台不符")
        digests = {}
        for name, path in expected.items():
            data = contents.extractfile(name).read()
            require(data == path.read_bytes(), f"包内文件与构建产物不符：{name}")
            digests[name] = hashlib.sha256(data).hexdigest()
        require(package["files"] == digests, "包内文件摘要不一致")
    print(f"已核对 RPC v9 安装包 {filename}  {checksum[0]}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--target", choices=PLATFORMS, default="x86_64-unknown-linux-gnu")
    parser.add_argument("--directory", type=Path, default=ROOT / "dist")
    parser.add_argument("--sdk-rev", action="store_true")
    args = parser.parse_args()
    author = json.loads((ROOT / "plugin.json").read_text())
    commit = verify_sources(author)
    if args.sdk_rev:
        print(commit)
    else:
        verify_package(author, args.directory, args.target)
