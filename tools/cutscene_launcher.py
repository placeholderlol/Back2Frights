#!/usr/bin/env python3
"""Back2Frights Cutscene Browser & Live Launcher (PyQt6).

Discovers cutscenes across PC level manifests using `back2frights-viewer --list-cutscenes`,
caches the catalog locally, auto-extracts missing `pc/sound/*.raw` Ogg Vorbis streams
from a local PC archive if configured, and launches live Vulkan playback.
"""

from __future__ import annotations

import json
import os
import random
import re
import subprocess
import sys
from dataclasses import asdict, dataclass, field
from pathlib import Path

from PyQt6.QtCore import QProcess, Qt, QThread, pyqtSignal
from PyQt6.QtGui import QFont
from PyQt6.QtWidgets import (
    QApplication,
    QCheckBox,
    QComboBox,
    QFileDialog,
    QFrame,
    QHBoxLayout,
    QHeaderView,
    QLabel,
    QLineEdit,
    QMainWindow,
    QMessageBox,
    QPlainTextEdit,
    QProgressBar,
    QPushButton,
    QTableWidget,
    QTableWidgetItem,
    QVBoxLayout,
    QWidget,
)

REPO_ROOT = Path(__file__).resolve().parent.parent
CACHE_PATH = Path.home() / ".cache" / "back2frights" / "cutscene_catalog.json"

DEFAULT_MANIFESTS: list[tuple[str, list[int]]] = [
    ("clubhouse", [182]),
    ("E1_L1", [182]),
    ("E1_L2", [182]),
    ("E1_L3", [182]),
    ("E1_L4", [182]),
    ("E1_Chase", [182]),
    ("e1_boss", [1278, 182]),
    ("E2_L1", [182]),
    ("E2_L2", [182]),
    ("E2_L3", [182]),
    ("E2_L4", [182]),
    ("E2_Chase", [182]),
    ("E2_Boss", [182]),
    ("E3_L1", [182]),
    ("E3_L2", [182]),
    ("E3_L3", [182]),
    ("E3_L4", [182]),
    ("E3_Chase", [182]),
    ("E3_Boss", [182]),
    ("E4_L1", [182]),
    ("E4_L2", [182]),
    ("E4_L3", [182]),
    ("E4_L4", [182]),
    ("E4_Chase", [182]),
    ("E4_Boss", [182]),
]

CUTSCENE_LINE_RE = re.compile(
    r"^\s+(\S+)\s+camera=(\S+)\s+shots=\s*(\d+)\s+dur=\s*([0-9.]+)s\s+actors=(\d+)\s+audio_hash=0x([0-9a-fA-F]+)"
)


@dataclass
class CutsceneEntry:
    name: str
    manifest: str
    camera: str
    shots: int
    duration_sec: float
    actors: int
    audio_hash: int
    extra_entries: list[int] = field(default_factory=lambda: [182])

    @property
    def episode_key(self) -> str:
        low = self.manifest.lower()
        if low.startswith("clubhouse"):
            return "Clubhouse"
        for ep in ("1", "2", "3", "4"):
            if low.startswith(f"e{ep}_"):
                return f"Episode {ep}"
        return "Other"

    @property
    def is_placeholder(self) -> bool:
        return (
            "placeholder" in self.camera.lower()
            or self.name.lower() == "placeholder"
        )

    @property
    def audio_suffix(self) -> str | None:
        if self.audio_hash == 0:
            return None
        return f"{self.audio_hash >> 8:06x}.raw"


def find_default_viewer() -> Path:
    for rel in (
        REPO_ROOT / "target" / "release" / "back2frights-viewer",
        REPO_ROOT / "target" / "debug" / "back2frights-viewer",
    ):
        if rel.is_file():
            return rel
    return REPO_ROOT / "target" / "release" / "back2frights-viewer"


def find_default_packfile() -> Path:
    candidates = [
        Path.home() / ".local/share/back2frights/rendering-sprint/Packfile.dat",
        Path.home() / ".local/share/back2frights/Packfile.dat",
    ]
    for p in candidates:
        if p.is_file():
            return p
    return candidates[0]


def find_default_sound_dir() -> Path:
    return Path.home() / ".local/share/back2frights/sound"


def find_default_zip() -> Path | None:
    p = Path.home() / "Downloads" / "First Frights.zip"
    return p if p.is_file() else None


def find_audio_in_dir(sound_dir: Path, suffix: str | None) -> Path | None:
    if not suffix or not sound_dir.is_dir():
        return None
    suffix_low = suffix.lower()
    for item in sound_dir.iterdir():
        if item.is_file() and item.name.lower().endswith(suffix_low):
            return item
    return None


class CatalogScanner(QThread):
    progress = pyqtSignal(int, int, str)
    finished_catalog = pyqtSignal(list)
    failed = pyqtSignal(str)

    def __init__(self, viewer: Path, packfile: Path) -> None:
        super().__init__()
        self.viewer = viewer
        self.packfile = packfile

    def run(self) -> None:
        if not self.viewer.is_file():
            self.failed.emit(f"Viewer binary not found: {self.viewer}")
            return
        if not self.packfile.is_file():
            self.failed.emit(f"Packfile not found: {self.packfile}")
            return

        results: list[CutsceneEntry] = []
        seen: set[tuple[str, str]] = set()
        total = len(DEFAULT_MANIFESTS)
        for idx, (manifest, extras) in enumerate(DEFAULT_MANIFESTS, start=1):
            if self.isInterruptionRequested():
                return
            self.progress.emit(idx, total, f"Scanning {manifest}...")
            cmd = [
                str(self.viewer),
                "--packfile",
                str(self.packfile),
                "--level",
                "--manifest",
                manifest,
                "--all-regions",
            ]
            for e in extras:
                cmd.extend(["--extra-entry", str(e)])
            cmd.append("--list-cutscenes")
            try:
                proc = subprocess.run(
                    cmd,
                    capture_output=True,
                    text=True,
                    timeout=30,
                    check=False,
                )
            except Exception:
                continue
            for line in proc.stdout.splitlines():
                m = CUTSCENE_LINE_RE.match(line)
                if not m:
                    continue
                name = m.group(1)
                key = (manifest.lower(), name.lower())
                if key in seen:
                    continue
                seen.add(key)
                results.append(
                    CutsceneEntry(
                        name=name,
                        manifest=manifest,
                        camera=m.group(2),
                        shots=int(m.group(3)),
                        duration_sec=float(m.group(4)),
                        actors=int(m.group(5)),
                        audio_hash=int(m.group(6), 16),
                        extra_entries=list(extras),
                    )
                )

        try:
            CACHE_PATH.parent.mkdir(parents=True, exist_ok=True)
            CACHE_PATH.write_text(
                json.dumps([asdict(e) for e in results], indent=2),
                encoding="utf-8",
            )
        except OSError:
            pass
        self.finished_catalog.emit(results)


class NumericItem(QTableWidgetItem):
    def __init__(self, text: str, sort_value: float) -> None:
        super().__init__(text)
        self._sort_value = sort_value

    def __lt__(self, other: QTableWidgetItem) -> bool:
        if isinstance(other, NumericItem):
            return self._sort_value < other._sort_value
        return super().__lt__(other)


DARK_QSS = """
QMainWindow, QWidget {
    background-color: #161822;
    color: #e6e9f2;
    font-family: "Inter", "Noto Sans", sans-serif;
    font-size: 13px;
}
QLineEdit, QComboBox, QPlainTextEdit {
    background-color: #1f2230;
    color: #eef1f8;
    border: 1px solid #32374d;
    border-radius: 6px;
    padding: 5px 8px;
}
QLineEdit:focus, QComboBox:focus {
    border-color: #6c8cff;
}
QPushButton {
    background-color: #252a3b;
    color: #eef1f8;
    border: 1px solid #38405a;
    border-radius: 6px;
    padding: 6px 14px;
    font-weight: 600;
}
QPushButton:hover {
    background-color: #303750;
}
QPushButton:disabled {
    color: #69708a;
    background-color: #1b1e2b;
    border-color: #272b3d;
}
QPushButton#playBtn {
    background-color: #3b6ef6;
    border-color: #5380ff;
    color: #ffffff;
}
QPushButton#playBtn:hover {
    background-color: #4f7ef9;
}
QPushButton#stopBtn {
    background-color: #b83b4a;
    border-color: #d64d5e;
    color: #ffffff;
}
QPushButton#stopBtn:hover {
    background-color: #cc4656;
}
QPushButton[filterActive="true"] {
    background-color: #3b6ef6;
    border-color: #5380ff;
    color: #ffffff;
}
QTableWidget {
    background-color: #1b1e2b;
    alternate-background-color: #202435;
    gridline-color: #2a2f44;
    border: 1px solid #30364c;
    border-radius: 6px;
    selection-background-color: #2d4d9e;
    selection-color: #ffffff;
}
QHeaderView::section {
    background-color: #222638;
    color: #b8c0d9;
    padding: 6px 8px;
    border: none;
    border-bottom: 1px solid #32374d;
    font-weight: 600;
}
QProgressBar {
    background-color: #1f2230;
    border: 1px solid #32374d;
    border-radius: 4px;
    text-align: center;
    height: 16px;
}
QProgressBar::chunk {
    background-color: #3b6ef6;
    border-radius: 3px;
}
"""


class CutsceneLauncherWindow(QMainWindow):
    def __init__(self) -> None:
        super().__init__()
        self.setWindowTitle("Back2Frights — Cutscene Player")
        self.resize(1020, 680)

        self.viewer_path = find_default_viewer()
        self.packfile_path = find_default_packfile()
        self.sound_dir = find_default_sound_dir()
        self.zip_path = find_default_zip()
        self.zip_index: dict[str, str] | None = None

        self.all_entries: list[CutsceneEntry] = []
        self.visible_entries: list[CutsceneEntry] = []
        self.active_episode = "All"
        self.scanner: CatalogScanner | None = None
        self.player_proc: QProcess | None = None

        self._build_ui()
        self._load_cached_or_scan()

    def _build_ui(self) -> None:
        root = QWidget()
        self.setCentralWidget(root)
        layout = QVBoxLayout(root)
        layout.setContentsMargins(14, 14, 14, 12)
        layout.setSpacing(10)

        # Header
        header = QHBoxLayout()
        title = QLabel("Back2Frights Cutscene Player")
        title_font = QFont()
        title_font.setPointSize(15)
        title_font.setBold(True)
        title.setFont(title_font)
        header.addWidget(title)
        header.addStretch()

        self.pack_btn = QPushButton("Packfile...")
        self.pack_btn.setToolTip(str(self.packfile_path))
        self.pack_btn.clicked.connect(self._choose_packfile)
        header.addWidget(self.pack_btn)

        self.sound_btn = QPushButton("Sound Dir...")
        self.sound_btn.setToolTip(str(self.sound_dir))
        self.sound_btn.clicked.connect(self._choose_sound_dir)
        header.addWidget(self.sound_btn)

        self.refresh_btn = QPushButton("Rescan")
        self.refresh_btn.clicked.connect(self._start_scan)
        header.addWidget(self.refresh_btn)
        layout.addLayout(header)

        # Episode filter pills + search
        filter_row = QHBoxLayout()
        self.ep_buttons: dict[str, QPushButton] = {}
        for ep in ("All", "Clubhouse", "Episode 1", "Episode 2", "Episode 3", "Episode 4"):
            btn = QPushButton(ep)
            btn.setProperty("filterActive", ep == "All")
            btn.clicked.connect(lambda checked=False, key=ep: self._set_episode(key))
            self.ep_buttons[ep] = btn
            filter_row.addWidget(btn)

        filter_row.addSpacing(8)
        self.search_box = QLineEdit()
        self.search_box.setPlaceholderText("Search cutscenes or levels...")
        self.search_box.textChanged.connect(self._refresh_table)
        filter_row.addWidget(self.search_box, 1)

        self.show_placeholders = QCheckBox("Placeholders")
        self.show_placeholders.setChecked(False)
        self.show_placeholders.toggled.connect(self._refresh_table)
        filter_row.addWidget(self.show_placeholders)
        layout.addLayout(filter_row)

        # Progress bar (shown during scan)
        self.progress = QProgressBar()
        self.progress.setVisible(False)
        layout.addWidget(self.progress)

        # Cutscene table
        self.table = QTableWidget(0, 6)
        self.table.setHorizontalHeaderLabels(
            ["Cutscene", "Level", "Shots", "Duration", "Actors", "Audio"]
        )
        self.table.setAlternatingRowColors(True)
        self.table.setSelectionBehavior(QTableWidget.SelectionBehavior.SelectRows)
        self.table.setSelectionMode(QTableWidget.SelectionMode.SingleSelection)
        self.table.setEditTriggers(QTableWidget.EditTrigger.NoEditTriggers)
        self.table.setSortingEnabled(True)
        self.table.verticalHeader().setVisible(False)
        hdr = self.table.horizontalHeader()
        hdr.setSectionResizeMode(0, QHeaderView.ResizeMode.Stretch)
        hdr.setSectionResizeMode(1, QHeaderView.ResizeMode.ResizeToContents)
        hdr.setSectionResizeMode(2, QHeaderView.ResizeMode.ResizeToContents)
        hdr.setSectionResizeMode(3, QHeaderView.ResizeMode.ResizeToContents)
        hdr.setSectionResizeMode(4, QHeaderView.ResizeMode.ResizeToContents)
        hdr.setSectionResizeMode(5, QHeaderView.ResizeMode.ResizeToContents)
        self.table.itemDoubleClicked.connect(lambda _: self._play_selected())
        self.table.itemSelectionChanged.connect(self._update_buttons)
        layout.addWidget(self.table, 1)

        # Playback controls bar
        ctrl_frame = QFrame()
        ctrl_layout = QHBoxLayout(ctrl_frame)
        ctrl_layout.setContentsMargins(0, 2, 0, 2)

        self.play_btn = QPushButton("▶  Play Cutscene")
        self.play_btn.setObjectName("playBtn")
        self.play_btn.setEnabled(False)
        self.play_btn.clicked.connect(self._play_selected)
        ctrl_layout.addWidget(self.play_btn)

        self.random_btn = QPushButton("🎲 Random")
        self.random_btn.clicked.connect(self._play_random)
        ctrl_layout.addWidget(self.random_btn)

        self.stop_btn = QPushButton("■  Stop")
        self.stop_btn.setObjectName("stopBtn")
        self.stop_btn.setEnabled(False)
        self.stop_btn.clicked.connect(self._stop_playback)
        ctrl_layout.addWidget(self.stop_btn)

        ctrl_layout.addStretch()

        ctrl_layout.addWidget(QLabel("Lighting:"))
        self.lighting_combo = QComboBox()
        self.lighting_combo.addItems(["PC Lighting (Original)", "Studio Light"])
        ctrl_layout.addWidget(self.lighting_combo)

        self.no_fog_cb = QCheckBox("No Fog")
        ctrl_layout.addWidget(self.no_fog_cb)

        ctrl_layout.addWidget(QLabel("Size:"))
        self.res_combo = QComboBox()
        self.res_combo.addItems(["1280x720", "1600x900", "1920x1080", "960x540"])
        ctrl_layout.addWidget(self.res_combo)

        self.log_toggle = QCheckBox("Log")
        self.log_toggle.toggled.connect(lambda on: self.log_view.setVisible(on))
        ctrl_layout.addWidget(self.log_toggle)
        layout.addWidget(ctrl_frame)

        # Collapsible log view
        self.log_view = QPlainTextEdit()
        self.log_view.setReadOnly(True)
        self.log_view.setMaximumHeight(130)
        self.log_view.setVisible(False)
        layout.addWidget(self.log_view)

        # Status bar
        self.status_label = QLabel("Ready")
        self.status_label.setStyleSheet("color: #9aa3be;")
        layout.addWidget(self.status_label)

    def _set_episode(self, ep: str) -> None:
        self.active_episode = ep
        for key, btn in self.ep_buttons.items():
            btn.setProperty("filterActive", key == ep)
            btn.style().unpolish(btn)
            btn.style().polish(btn)
        self._refresh_table()

    def _choose_packfile(self) -> None:
        path, _ = QFileDialog.getOpenFileName(
            self, "Select Packfile.dat", str(self.packfile_path.parent), "Packfile (*.dat);;All (*)"
        )
        if path:
            self.packfile_path = Path(path)
            self.pack_btn.setToolTip(str(self.packfile_path))
            self._start_scan()

    def _choose_sound_dir(self) -> None:
        path = QFileDialog.getExistingDirectory(
            self, "Select pc/sound Directory", str(self.sound_dir)
        )
        if path:
            self.sound_dir = Path(path)
            self.sound_btn.setToolTip(str(self.sound_dir))
            self._refresh_table()

    def _load_cached_or_scan(self) -> None:
        if CACHE_PATH.is_file():
            try:
                raw = json.loads(CACHE_PATH.read_text(encoding="utf-8"))
                self.all_entries = [CutsceneEntry(**item) for item in raw]
                self._refresh_table()
                self.status_label.setText(
                    f"Loaded {len(self.all_entries)} cutscenes from cache. Double-click any row to play."
                )
                return
            except Exception:
                pass
        self._start_scan()

    def _start_scan(self) -> None:
        if self.scanner and self.scanner.isRunning():
            return
        self.refresh_btn.setEnabled(False)
        self.progress.setVisible(True)
        self.progress.setRange(0, len(DEFAULT_MANIFESTS))
        self.progress.setValue(0)
        self.status_label.setText("Scanning Packfile.dat manifests for cutscenes...")

        self.scanner = CatalogScanner(self.viewer_path, self.packfile_path)
        self.scanner.progress.connect(self._on_scan_progress)
        self.scanner.finished_catalog.connect(self._on_scan_finished)
        self.scanner.failed.connect(self._on_scan_failed)
        self.scanner.start()

    def _on_scan_progress(self, cur: int, total: int, msg: str) -> None:
        self.progress.setRange(0, total)
        self.progress.setValue(cur)
        self.status_label.setText(msg)

    def _on_scan_finished(self, entries: list[CutsceneEntry]) -> None:
        self.all_entries = entries
        self.progress.setVisible(False)
        self.refresh_btn.setEnabled(True)
        self._refresh_table()
        self.status_label.setText(
            f"Found {len(entries)} cutscenes across {len({e.manifest for e in entries})} levels."
        )

    def _on_scan_failed(self, err: str) -> None:
        self.progress.setVisible(False)
        self.refresh_btn.setEnabled(True)
        self.status_label.setText(f"Scan failed: {err}")
        QMessageBox.warning(self, "Scan Failed", err)

    def _ensure_zip_index(self) -> dict[str, str]:
        if self.zip_index is not None:
            return self.zip_index
        self.zip_index = {}
        if not self.zip_path or not self.zip_path.is_file():
            return self.zip_index
        try:
            proc = subprocess.run(
                ["unzip", "-Z1", str(self.zip_path)],
                capture_output=True,
                text=True,
                timeout=10,
                check=False,
            )
            for line in proc.stdout.splitlines():
                low = line.lower()
                if low.startswith("pc/sound/") and low.endswith(".raw"):
                    base = Path(line).name.lower()
                    if len(base) >= 10:
                        self.zip_index[base[-10:]] = line
        except Exception:
            pass
        return self.zip_index

    def _audio_status(self, entry: CutsceneEntry) -> str:
        suffix = entry.audio_suffix
        if not suffix:
            return "—"
        if find_audio_in_dir(self.sound_dir, suffix):
            return "✓ ready"
        if suffix in self._ensure_zip_index():
            return "↓ zip"
        return "missing"

    def _refresh_table(self) -> None:
        query = self.search_box.text().strip().lower()
        show_ph = self.show_placeholders.isChecked()

        filtered = []
        for entry in self.all_entries:
            if not show_ph and entry.is_placeholder:
                continue
            if self.active_episode != "All" and entry.episode_key != self.active_episode:
                continue
            if query and query not in entry.name.lower() and query not in entry.manifest.lower():
                continue
            filtered.append(entry)

        self.visible_entries = filtered
        self.table.setSortingEnabled(False)
        self.table.setRowCount(len(filtered))

        for row, entry in enumerate(filtered):
            name_item = QTableWidgetItem(entry.name)
            name_item.setData(Qt.ItemDataRole.UserRole, entry)
            level_item = QTableWidgetItem(entry.manifest)
            shots_item = NumericItem(str(entry.shots), entry.shots)
            shots_item.setTextAlignment(Qt.AlignmentFlag.AlignRight | Qt.AlignmentFlag.AlignVCenter)
            dur_item = NumericItem(f"{entry.duration_sec:.1f}s", entry.duration_sec)
            dur_item.setTextAlignment(Qt.AlignmentFlag.AlignRight | Qt.AlignmentFlag.AlignVCenter)
            actors_item = NumericItem(str(entry.actors), entry.actors)
            actors_item.setTextAlignment(Qt.AlignmentFlag.AlignRight | Qt.AlignmentFlag.AlignVCenter)
            audio_item = QTableWidgetItem(self._audio_status(entry))
            audio_item.setTextAlignment(Qt.AlignmentFlag.AlignCenter)

            self.table.setItem(row, 0, name_item)
            self.table.setItem(row, 1, level_item)
            self.table.setItem(row, 2, shots_item)
            self.table.setItem(row, 3, dur_item)
            self.table.setItem(row, 4, actors_item)
            self.table.setItem(row, 5, audio_item)

        self.table.setSortingEnabled(True)
        self._update_buttons()

    def _selected_entry(self) -> CutsceneEntry | None:
        rows = self.table.selectionModel().selectedRows()
        if not rows:
            return None
        item = self.table.item(rows[0].row(), 0)
        return item.data(Qt.ItemDataRole.UserRole) if item else None

    def _update_buttons(self) -> None:
        has_sel = self._selected_entry() is not None
        self.play_btn.setEnabled(has_sel)
        self.random_btn.setEnabled(bool(self.visible_entries))

    def _ensure_audio_extracted(self, entry: CutsceneEntry) -> None:
        suffix = entry.audio_suffix
        if not suffix or find_audio_in_dir(self.sound_dir, suffix):
            return
        zip_member = self._ensure_zip_index().get(suffix)
        if not zip_member or not self.zip_path:
            return
        self.sound_dir.mkdir(parents=True, exist_ok=True)
        out_path = self.sound_dir / Path(zip_member).name
        self.status_label.setText(f"Extracting {out_path.name} from archive...")
        QApplication.processEvents()
        try:
            with out_path.open("wb") as fh:
                subprocess.run(
                    ["unzip", "-p", str(self.zip_path), zip_member],
                    stdout=fh,
                    stderr=subprocess.DEVNULL,
                    timeout=15,
                    check=True,
                )
        except Exception as exc:
            self.log_view.appendPlainText(f"Audio extract failed: {exc}")

    def _play_random(self) -> None:
        if not self.visible_entries:
            return
        entry = random.choice(self.visible_entries)
        for row in range(self.table.rowCount()):
            item = self.table.item(row, 0)
            if item and item.data(Qt.ItemDataRole.UserRole) is entry:
                self.table.selectRow(row)
                self.table.scrollToItem(item)
                break
        self._launch_entry(entry)

    def _play_selected(self) -> None:
        entry = self._selected_entry()
        if entry:
            self._launch_entry(entry)

    def _launch_entry(self, entry: CutsceneEntry) -> None:
        self._stop_playback()
        if not self.viewer_path.is_file():
            QMessageBox.critical(
                self,
                "Viewer Not Built",
                f"Could not find {self.viewer_path}.\nRun `cargo build --release -p back2frights-viewer` first.",
            )
            return

        self._ensure_audio_extracted(entry)

        width, height = self.res_combo.currentText().split("x")
        args = [
            "--packfile",
            str(self.packfile_path),
            "--level",
            "--manifest",
            entry.manifest,
            "--all-regions",
        ]
        for extra in entry.extra_entries:
            args.extend(["--extra-entry", str(extra)])
        args.extend(
            [
                "--cutscene",
                entry.name,
                "--width",
                width,
                "--height",
                height,
            ]
        )
        if self.sound_dir.is_dir():
            args.extend(["--sound-dir", str(self.sound_dir)])
        if self.lighting_combo.currentIndex() == 1:
            args.append("--studio-light")
        if self.no_fog_cb.isChecked():
            args.append("--no-fog")

        self.log_view.clear()
        self.log_view.appendPlainText(f"$ {self.viewer_path.name} " + " ".join(args))

        proc = QProcess(self)
        proc.setProcessChannelMode(QProcess.ProcessChannelMode.MergedChannels)
        proc.readyReadStandardOutput.connect(self._on_proc_output)
        proc.finished.connect(self._on_proc_finished)
        proc.start(str(self.viewer_path), args)

        self.player_proc = proc
        self.stop_btn.setEnabled(True)
        self.status_label.setText(
            f"Playing '{entry.name}' ({entry.manifest}, {entry.shots} shots, {entry.duration_sec:.1f}s)..."
        )
        self._refresh_audio_cell(entry)

    def _refresh_audio_cell(self, entry: CutsceneEntry) -> None:
        status = self._audio_status(entry)
        for row in range(self.table.rowCount()):
            item = self.table.item(row, 0)
            if item and item.data(Qt.ItemDataRole.UserRole) is entry:
                audio_item = self.table.item(row, 5)
                if audio_item:
                    audio_item.setText(status)
                break

    def _on_proc_output(self) -> None:
        if not self.player_proc:
            return
        data = bytes(self.player_proc.readAllStandardOutput()).decode("utf-8", errors="replace")
        if data:
            self.log_view.appendPlainText(data.rstrip())

    def _on_proc_finished(self, exit_code: int, _status: QProcess.ExitStatus) -> None:
        self.stop_btn.setEnabled(False)
        self.player_proc = None
        if exit_code == 0:
            self.status_label.setText("Playback finished.")
        else:
            self.status_label.setText(f"Viewer exited with code {exit_code} (enable Log to inspect).")

    def _stop_playback(self) -> None:
        if self.player_proc and self.player_proc.state() != QProcess.ProcessState.NotRunning:
            self.player_proc.terminate()
            if not self.player_proc.waitForFinished(1500):
                self.player_proc.kill()
                self.player_proc.waitForFinished(1000)
        self.player_proc = None
        self.stop_btn.setEnabled(False)

    def keyPressEvent(self, event) -> None:
        if event.key() in (Qt.Key.Key_Return, Qt.Key.Key_Enter) and self.table.hasFocus():
            self._play_selected()
            return
        if event.key() == Qt.Key.Key_Escape:
            self._stop_playback()
            return
        super().keyPressEvent(event)

    def closeEvent(self, event) -> None:
        if self.scanner and self.scanner.isRunning():
            self.scanner.requestInterruption()
            self.scanner.wait(1500)
        self._stop_playback()
        super().closeEvent(event)


def main() -> int:
    app = QApplication(sys.argv)
    app.setStyleSheet(DARK_QSS)
    win = CutsceneLauncherWindow()
    win.show()
    return app.exec()


if __name__ == "__main__":
    raise SystemExit(main())
