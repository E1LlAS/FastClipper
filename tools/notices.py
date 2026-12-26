"""Собирает THIRD-PARTY-NOTICES.txt: все Rust-библиотеки, вошедшие в сборку под Windows, их лицензии и тексты лицензий.
Запуск из корня проекта:  cargo metadata --format-version 1 --filter-platform x86_64-pc-windows-msvc > meta.json
                          python tools/notices.py meta.json"""
import hashlib, json, os, re, sys
d = json.load(open(sys.argv[1], encoding="utf-8"))
ids = {n["id"] for n in d["resolve"]["nodes"]}
pk = sorted((p for p in d["packages"] if p["id"] in ids and p["name"] != "fastclipper"), key=lambda p: (p["name"].lower(), p["version"]))
texts = {}   # хэш -> (текст, [библиотеки])
rows = []
for p in pk:
    root = os.path.dirname(p["manifest_path"])
    found = []
    for f in sorted(os.listdir(root)):
        if re.match(r"(?i)^(licen[sc]e|copying|notice|unlicense|copyright)", f) and os.path.isfile(os.path.join(root, f)):
            t = open(os.path.join(root, f), encoding="utf-8", errors="replace").read().replace("\r\n", "\n").strip()
            if not t or len(t) > 60000:
                continue
            h = hashlib.sha1(re.sub(r"\s+", " ", t).encode()).hexdigest()[:10]
            texts.setdefault(h, (t, []))[1].append(f"{p['name']} {p['version']}")
            found.append(h)
    # шрифты egui лежат с лицензиями в подпапке fonts
    fd = os.path.join(root, "fonts")
    if p["name"] == "epaint_default_fonts" and os.path.isdir(fd):
        for f in sorted(os.listdir(fd)):
            if f.lower().endswith(".txt"):
                t = open(os.path.join(fd, f), encoding="utf-8", errors="replace").read().replace("\r\n", "\n").strip()
                h = hashlib.sha1(re.sub(r"\s+", " ", t).encode()).hexdigest()[:10]
                texts.setdefault(h, (t, []))[1].append(f"{p['name']} {p['version']} ({f})")
                found.append(h)
    # В сборке без расширений TGS использует встроенные ThorVG и RapidJSON.
    if p["name"] == "sk-thorvg-sys":
        for component, path in [("ThorVG", "thorvg/LICENSE"),
                                ("RapidJSON", "thorvg/src/loaders/lottie/rapidjson/LICENSE")]:
            with open(os.path.join(root, path), encoding="utf-8") as license_file:
                t = "\n".join(line.rstrip() for line in license_file.read().splitlines()).strip()
            h = hashlib.sha1(re.sub(r"\s+", " ", t).encode()).hexdigest()[:10]
            texts.setdefault(h, (t, []))[1].append(f"{p['name']} {p['version']} ({component})")
            found.append(h)
    rows.append((p["name"], p["version"], p.get("license") or "см. файл лицензии", p.get("repository") or "", found))
out = ["THIRD-PARTY NOTICES", "",
       "FastClipper is built from the components below. Each keeps its own licence;",
       "the FastClipper Source-Available License does not apply to them.", "",
       "1. Fonts and models", "",
       "- Phosphor Icons (assets/Phosphor.ttf and adapted vector outlines in src/w/symbols): MIT, see assets/Phosphor-LICENSE.txt",
       '- VKUI gear_outline_24 (assets/VKUI-gear-outline-24.svg and derived .png): MIT, (c) VK LLC.',
       '  https://github.com/VKCOM/icons/blob/0ce6ef6ecf5e5333fd7e4d8e8fa714c9651cfa08/packages/icons/src/svg/24/gear_outline_24.svg',
       '  Licence: assets/VKUI-gear-LICENSE.txt; reproduced below for binary distributions.',
       "- SeetaFace face detection model (assets/seeta_fd_frontal_v1.0.bin, used through the rustface crate):",
       "  BSD-2-Clause, (c) 2016 VIPL group, ICT, Chinese Academy of Sciences; see assets/SeetaFace-LICENSE.txt",
       "- Default interface fonts shipped with the egui library (crate epaint_default_fonts):",
       "  Ubuntu-Light (Ubuntu Font Licence 1.0), Hack (MIT), NotoEmoji and emoji-icon-font (OFL-1.1 / MIT).",
       "  Their licence texts are reproduced in section 3 under epaint_default_fonts.", "",
       "2. Programs downloaded at run time (not distributed by the FastClipper authors)", "",
       "- ffmpeg: downloaded from its publishers' builds; GPL/LGPL, https://ffmpeg.org/legal.html",
       "- yt-dlp: Unlicense, https://github.com/yt-dlp/yt-dlp",
       "- whisper.cpp and its speech models: MIT, https://github.com/ggerganov/whisper.cpp", "- Real-ESRGAN (realesrgan-ncnn-vulkan) and its models: BSD-3-Clause, https://github.com/xinntao/Real-ESRGAN", "",
       f"3. Rust crates compiled into the program ({len(rows)})", ""]
for n, v, lic, repo, found in rows:
    out.append(f"- {n} {v} | {lic} | {repo}" + (f" | texts: {', '.join(found)}" if found else ""))
out += ["", "4. Licence texts", "", "Identical texts are printed once; the line before each text lists the crates it came from.", ""]
for h, (t, who) in sorted(texts.items(), key=lambda x: -len(x[1][1])):
    out += ["=" * 78, f"[{h}] {len(who)} crate(s): " + ", ".join(who[:40]) + (" ..." if len(who) > 40 else ""), "=" * 78, t, ""]
with open("assets/VKUI-gear-LICENSE.txt", encoding="utf-8") as gear_license:
    out += ["", "VKUI gear_outline_24 — MIT licence", "", gear_license.read().strip(), ""]
with open("assets/UltraFace-LICENSE.txt", encoding="utf-8") as face_license:
    out += ["UltraFace version-RFB-640.onnx (ultraface-rfb640.onnx)", "https://github.com/Linzaer/Ultra-Light-Fast-Generic-Face-Detector-1MB", face_license.read().strip()]
open("THIRD-PARTY-NOTICES.txt", "w", encoding="utf-8", newline="\n").write("\n".join(out) + "\n")
print(len(rows), "crates,", len(texts), "texts,", sum(1 for r in rows if not r[4]), "without a licence file")
