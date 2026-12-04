//! Statistic 代码统计 — OpenIDEA 插件。
//!
//! WASM 侧只读项目文件、在本机计算行数并把结果推给沙箱面板；界面由
//! `web/index.html` 渲染。不联网、不执行程序、不写项目文件。
//!
//! 状态放在 `host::storage`：插件实例会被 IDE 回收再重建，`init` 也未必
//! 先于其它视图消息到达，所以每个入口都先 `ensure_loaded()`。

mod annotate;
mod editor;
mod pane;
mod prefs;
mod providers;
mod scan;

use openidea_plugin::{
    Error, FileDecoration, Invocation, Plugin, Project, StatusItem, host, register_plugin,
    views::{View, ViewEvent, Viewport, Views},
};
use prefs::{DEFAULT_EXCLUDES, Prefs};
use scan::{
    Acc, FileRow, HIGH_RISK, Report, count_lines, group_number, is_binary, is_code, language_of,
    measure, relative_path, risk_score, should_exclude,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// 与 plugin.toml 的 `[[contributes.views]] id` 一致。
const VIEW: &str = "statistic";
/// v2：0.2.0 的 Report 多了文件级结果，换键让旧缓存自然失效、升级后重扫一次。
const KEY_STATE: &str = "jiusi.statistic:state:v2";
/// 与 plugin.toml 的 `[[contributes.statusBar]] id` 一致。
const STATUS_ID: &str = "jiusi.statistic.lines";
/// 项目树标注的 set id；换名字等于放弃旧标注，别随便改。
const DECORATION_SET: &str = "jiusi.statistic.risk";
/// 文件备注（API 1.7）单独一个 set：和徽标互不覆盖，可以分别开关。
const NOTE_SET: &str = "jiusi.statistic.note";
/// 最多给这么多个文件加项目树标记，避免几万次宿主调用。
const MAX_DECORATED: usize = 150;
/// 单次扫描最多处理的文件数，防止超大仓库卡住命令预算。
const MAX_FILES: u32 = 20_000;
/// 每处理这么多文件续一次长任务预算、检查一次取消。
const REPORT_EVERY: usize = 200;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct State {
    report: Option<Report>,
    group: String,
    sort: String,
    /// 面板里改过的排除目录；`None` 表示用设置面板的默认值。
    exclude: Option<String>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            report: None,
            group: "language".to_string(),
            sort: "lines".to_string(),
            exclude: None,
        }
    }
}

impl State {
    fn normalize(mut self) -> Self {
        if !matches!(self.group.as_str(), "language" | "directory" | "file") {
            self.group = "language".to_string();
        }
        if !matches!(
            self.sort.as_str(),
            "lines" | "code" | "files" | "name" | "risk" | "complexity" | "todos"
        ) {
            self.sort = "lines".to_string();
        }
        self
    }
}

#[derive(Default)]
struct ProjectSlot {
    state: State,
    /// 最近一次扫描的错误，展示在面板底部（不覆盖上次的统计结果）。
    error: Option<String>,
    /// 项目根，用来把相对路径拼成绝对路径；插件重启后为空，重新扫描再填。
    root: String,
    busy: bool,
    loaded: bool,
}

#[derive(Default)]
pub struct Statistic {
    slots: BTreeMap<String, ProjectSlot>,
}

pub(crate) fn normalize_root(root: &str) -> String {
    let slash = root.replace('\\', "/");
    let trimmed = slash.trim_end_matches('/');
    if trimmed.is_empty() && !slash.is_empty() {
        "/".to_string()
    } else {
        trimmed.to_string()
    }
}

fn fnv1a_64(input: &str) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in input.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

pub(crate) fn scoped_id(base: &str, norm_root: &str) -> String {
    if norm_root.is_empty() {
        base.to_string()
    } else {
        format!("{base}:{:016x}", fnv1a_64(norm_root))
    }
}

fn storage_key(norm_root: &str) -> String {
    scoped_id(KEY_STATE, norm_root)
}

fn decoration_set(norm_root: &str) -> String {
    scoped_id(DECORATION_SET, norm_root)
}

fn note_set(norm_root: &str) -> String {
    scoped_id(NOTE_SET, norm_root)
}

/// 项目内相对路径 → 绝对路径；已为绝对路径或拿不到根目录时原样返回。
fn absolute_path(root: &str, path: &str) -> String {
    let bytes = path.as_bytes();
    let is_windows_abs = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'/' | b'\\');
    if path.starts_with('/') || is_windows_abs || root.is_empty() {
        return path.to_string();
    }
    format!(
        "{}/{}",
        root.trim_end_matches(['/', '\\']),
        path.trim_start_matches(['/', '\\'])
    )
}

fn resolve_project(ctx: &Invocation) -> Result<Project, String> {
    if let Some(project) = ctx.project() {
        return Ok(project);
    }
    host::projects()
        .map_err(friendly)?
        .into_iter()
        .next()
        .ok_or_else(|| "当前没有打开的项目，请先打开一个项目再统计".to_string())
}

fn resolve_root(ctx: &Invocation) -> (String, String) {
    let raw = ctx.project().and_then(|p| p.root().ok()).or_else(|| {
        host::projects()
            .ok()
            .and_then(|ps| ps.into_iter().next())
            .and_then(|p| p.root().ok())
    });
    match raw {
        Some(r) => (normalize_root(&r), r),
        None => (String::new(), String::new()),
    }
}

impl Statistic {
    fn load_slot(&mut self, key: &str, raw_root: &str) {
        let storage_id = storage_key(key);
        let state = host::storage::get(&storage_id)
            .ok()
            .flatten()
            .and_then(|s| serde_json::from_str::<State>(&s).ok())
            .unwrap_or_default()
            .normalize();
        let slot = self.slots.entry(key.to_string()).or_default();
        slot.state = state;
        slot.error = None;
        slot.busy = false;
        slot.loaded = true;
        if !raw_root.is_empty() {
            slot.root = raw_root.to_string();
        }
    }

    fn ensure_loaded(&mut self, key: &str, raw_root: &str) {
        let loaded = self.slots.get(key).is_some_and(|s| s.loaded);
        if !loaded {
            self.load_slot(key, raw_root);
        } else if !raw_root.is_empty()
            && let Some(slot) = self.slots.get_mut(key)
        {
            slot.root = raw_root.to_string();
        }
    }

    fn save(&self, key: &str) {
        if let Some(slot) = self.slots.get(key)
            && let Ok(s) = serde_json::to_string(&slot.state)
        {
            let _ = host::storage::set(&storage_key(key), &s);
        }
    }

    fn prefs(&self, key: &str) -> Prefs {
        let exclude = self.slots.get(key).and_then(|s| s.state.exclude.as_deref());
        Prefs::load().with_override(exclude)
    }

    pub(crate) fn global_prefs(&self) -> Prefs {
        Prefs::load()
    }

    /// 设置面板的默认值，或面板里覆盖后的值（回显给输入框）。
    fn effective_exclude(&self, key: &str) -> String {
        self.slots
            .get(key)
            .and_then(|s| s.state.exclude.clone())
            .unwrap_or_else(|| {
                host::setting_string("excludeDirs").unwrap_or_else(|| DEFAULT_EXCLUDES.to_string())
            })
    }

    fn snapshot(&self, key: &str, client_id: Option<&str>) -> Value {
        let slot = self.slots.get(key);
        let state = slot.map(|s| &s.state);
        let mut val = json!({
            "type": "snapshot",
            "projectRoot": key,
            "report": serde_json::to_value(state.and_then(|s| s.report.as_ref())).unwrap_or(Value::Null),
            "group": state.map_or("language", |s| s.group.as_str()),
            "sort": state.map_or("lines", |s| s.sort.as_str()),
            "exclude": self.effective_exclude(key),
            "busy": slot.is_some_and(|s| s.busy),
            "error": slot.and_then(|s| s.error.clone()),
            "maxFiles": MAX_FILES,
        });
        if let Some(id) = client_id
            && let Some(obj) = val.as_object_mut()
        {
            obj.insert("clientId".to_string(), Value::String(id.to_string()));
        }
        val
    }

    fn push(&self, key: &str, client_id: Option<&str>) {
        let _ = host::post_view_message(VIEW, &self.snapshot(key, client_id).to_string());
    }

    fn update_status(&self, key: &str) {
        if !self.prefs(key).show_status_bar {
            let _ = host::remove_window_status_item(STATUS_ID);
            host::remove_status_item(STATUS_ID);
            return;
        }
        let text = match self.slots.get(key).and_then(|s| s.state.report.as_ref()) {
            Some(r) => format!("{} 行", group_number(r.lines.total)),
            None => "—".to_string(),
        };
        let item = StatusItem {
            text,
            tooltip: Some("点击重新统计项目代码行数".to_string()),
            command: Some("refresh".to_string()),
        };
        if host::set_window_status_item(STATUS_ID, &item).is_err() {
            host::set_status_item(STATUS_ID, &item);
        }
    }

    /// 侧边栏图标上的角标（API 1.21）：高风险文件数，最多四个字符。
    ///
    /// 状态栏已经显示总行数，角标只回答「有没有该处理的」这一个问题，
    /// 所以只在有高风险文件时出现，为 0 就清掉——空角标比没有角标更抢眼。
    fn update_badge(&self, key: &str) {
        if !self.prefs(key).view_badge {
            let _ = host::set_view_badge(VIEW, None);
            return;
        }
        let count = self
            .slots
            .get(key)
            .and_then(|s| s.state.report.as_ref())
            .map(|r| r.file_rows.iter().filter(|r| r.score >= HIGH_RISK).count())
            .unwrap_or(0);
        let badge = match count {
            0 => None,
            n if n > 99 => Some("99+".to_string()),
            n => Some(n.to_string()),
        };
        let _ = host::set_view_badge(VIEW, badge.as_deref());
    }

    /// 高风险文件的相对路径集合，供项目树分组用（API 1.21）。
    ///
    /// 之所以不在这里重新扫盘：`modify-children` 是同步回调，宿主在展开
    /// 每个目录时都会调一次，现场扫文件必然超时。用上次扫描的结果就够，
    /// 因为分组是「展示」，不是「检测」。
    pub(crate) fn risky_paths(&mut self, ctx: &Invocation) -> std::collections::HashSet<String> {
        let (key, raw_root) = resolve_root(ctx);
        self.ensure_loaded(&key, &raw_root);
        let prefs = self.prefs(&key);
        if !prefs.risk_group {
            return std::collections::HashSet::new();
        }
        let Some(report) = self.slots.get(&key).and_then(|s| s.state.report.as_ref()) else {
            return std::collections::HashSet::new();
        };
        let paths: Vec<String> = report
            .file_rows
            .iter()
            .filter(|r| r.score >= HIGH_RISK)
            .take(MAX_DECORATED)
            .map(|r| r.path.clone())
            .collect();
        pane::risk_set(&paths)
    }

    /// 扫描当前窗口所属项目（回退到第一个打开的项目）。`Ok(None)` 表示用户取消了，保留上次结果。
    fn run_scan(
        &self,
        ctx: &Invocation,
        prefs: &Prefs,
    ) -> Result<Option<(Report, String)>, String> {
        let project = resolve_project(ctx)?;
        let root = project.root().map_err(friendly)?;
        let files = project.find_files("**/*", MAX_FILES).map_err(friendly)?;

        let task = host::begin_task("Statistic: 正在统计代码行数", true);
        let total = files.len();
        let mut acc = Acc::default();

        for (i, path) in files.iter().enumerate() {
            if i % REPORT_EVERY == 0 {
                task.report(i as u32, Some(total as u32), Some("正在读取项目文件"));
                if task.is_cancelled() {
                    return Ok(None);
                }
            }
            let rel = relative_path(&root, path);
            if should_exclude(&rel, &prefs.excludes, prefs.include_hidden) {
                continue;
            }
            let text = match project.read_file(path) {
                Ok(text) => text,
                Err(_) => {
                    acc.skip();
                    continue;
                }
            };
            if is_binary(&text) || text.len() > prefs.max_file_bytes {
                acc.skip();
                continue;
            }
            let spec = language_of(&rel);
            let lines = count_lines(&text, spec);
            let metrics = measure(&text, spec);
            // 文档、配置、JSON 不算复杂度，风险分固定为 0，避免它们霸占「该重构」列表。
            let score = if is_code(spec) {
                risk_score(&metrics, lines, &prefs.limits)
            } else {
                0
            };
            acc.add_file(&rel, spec.name, text.len(), lines, &metrics, score);
        }

        task.report(total as u32, Some(total as u32), Some("统计完成"));
        let normalized = root.replace('\\', "/");
        let name = normalized
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap_or("");
        let label = if name.is_empty() { "项目" } else { name };
        Ok(Some((
            acc.finish(label, files.len() >= MAX_FILES as usize),
            root,
        )))
    }

    /// 把高风险文件标到项目树上：徽标最多两个字符，细节放 tooltip。
    /// 每次扫描前先清空，避免删掉的文件留下幽灵标记。
    fn apply_decorations(&self, key: &str, root: &str, report: &Report, prefs: &Prefs) {
        let set_id = decoration_set(key);
        let _ = host::clear_file_decorations(&set_id);
        if !prefs.decorate_tree {
            return;
        }
        for (marked, row) in report
            .file_rows
            .iter()
            .filter(|r| r.score >= HIGH_RISK)
            .enumerate()
        {
            if marked >= MAX_DECORATED {
                break;
            }
            let (badge, style) = if row.score >= 70 {
                ("!!", "error")
            } else {
                ("!", "warning")
            };
            let _ = host::set_file_decoration(
                &absolute_path(root, &row.path),
                &set_id,
                &FileDecoration {
                    badge: Some(badge.to_string()),
                    style: style.to_string(),
                    tooltip: Some(decorate_tooltip(row)),
                },
            );
        }
    }

    /// 文件备注（Plugin API 1.7）：在项目树的文件名后面跟一行灰色小字。
    /// 徽标只能放两个字符，放不下「多少行 · CC · 最长函数」，备注刚好补上这个缺口。
    /// 只给非低风险的文件加，免得整棵树都是字。
    fn apply_file_notes(&self, key: &str, root: &str, report: &Report, prefs: &Prefs) {
        let set_id = note_set(key);
        let _ = host::clear_file_decorations(&set_id);
        if !prefs.file_notes {
            return;
        }
        for (marked, row) in report
            .file_rows
            .iter()
            .filter(|r| r.score >= HIGH_RISK)
            .enumerate()
        {
            if marked >= MAX_DECORATED {
                break;
            }
            let _ = host::set_file_note(
                &absolute_path(root, &row.path),
                &set_id,
                &file_note(row),
                Some(&decorate_tooltip(row)),
            );
        }
    }

    fn scan(&mut self, ctx: &Invocation, client_id: Option<&str>) {
        let (key, raw_root) = resolve_root(ctx);
        self.ensure_loaded(&key, &raw_root);
        if self.slots.get(&key).is_some_and(|s| s.busy) {
            return;
        }
        if let Some(slot) = self.slots.get_mut(&key) {
            slot.busy = true;
        }
        self.push(&key, client_id);

        let prefs = self.prefs(&key);
        let result = self.run_scan(ctx, &prefs);
        if let Some(slot) = self.slots.get_mut(&key) {
            slot.busy = false;
        }

        let push_key = match result {
            Ok(Some((report, root))) => {
                let actual_key = normalize_root(&root);
                if actual_key != key
                    && let Some(prev_state) = self.slots.get(&key).map(|s| s.state.clone())
                {
                    let slot = self.slots.entry(actual_key.clone()).or_default();
                    if !slot.loaded {
                        slot.state = prev_state;
                        slot.loaded = true;
                    }
                }
                self.apply_decorations(&actual_key, &root, &report, &prefs);
                self.apply_file_notes(&actual_key, &root, &report, &prefs);
                // 行尾标注（API 1.16）：把最长函数那行标出来，悬停是 Markdown 卡片。
                annotate::apply(&root, &report.file_rows, prefs.line_annotations);
                let slot = self.slots.entry(actual_key.clone()).or_default();
                slot.root = root;
                slot.state.report = Some(report);
                slot.error = None;
                slot.loaded = true;
                actual_key
            }
            // 用户取消：保留上一次的结果，也不显示错误。
            Ok(None) => {
                if let Some(slot) = self.slots.get_mut(&key) {
                    slot.error = None;
                }
                key
            }
            Err(message) => {
                if let Some(slot) = self.slots.get_mut(&key) {
                    slot.error = Some(message);
                }
                key
            }
        };

        self.save(&push_key);
        self.update_status(&push_key);
        self.update_badge(&push_key);
        // 项目树分组（API 1.21）：扫描完要让宿主重算一次窗格，否则树里还是旧分组。
        if prefs.risk_group {
            pane::refresh();
        }
        self.push(&push_key, client_id);
    }

    fn on_message(&mut self, text: &str, ctx: &Invocation) {
        let msg: Value = match serde_json::from_str(text) {
            Ok(v) => v,
            Err(_) => return,
        };
        let kind = msg.get("type").and_then(Value::as_str).unwrap_or("");
        let client_id = msg.get("clientId").and_then(Value::as_str);
        let (key, raw_root) = resolve_root(ctx);
        if kind != "init" {
            self.ensure_loaded(&key, &raw_root);
        }
        match kind {
            "init" => {
                self.load_slot(&key, &raw_root);
                self.update_status(&key);
                let has_report = self
                    .slots
                    .get(&key)
                    .is_some_and(|s| s.state.report.is_some());
                if !has_report {
                    self.scan(ctx, client_id);
                } else {
                    self.push(&key, client_id);
                }
            }
            "refresh" => self.scan(ctx, client_id),
            "setGroup" => {
                if let Some(v) = msg.get("value").and_then(Value::as_str)
                    && matches!(v, "language" | "directory" | "file")
                {
                    if let Some(slot) = self.slots.get_mut(&key) {
                        slot.state.group = v.to_string();
                    }
                    self.save(&key);
                    self.push(&key, client_id);
                }
            }
            "setSort" => {
                if let Some(v) = msg.get("value").and_then(Value::as_str)
                    && matches!(
                        v,
                        "lines" | "code" | "files" | "name" | "risk" | "complexity" | "todos"
                    )
                {
                    if let Some(slot) = self.slots.get_mut(&key) {
                        slot.state.sort = v.to_string();
                    }
                    self.save(&key);
                    self.push(&key, client_id);
                }
            }
            "openFile" => {
                let path = msg.get("path").and_then(Value::as_str).unwrap_or("");
                if path.is_empty() {
                    return;
                }
                let root = if raw_root.is_empty() {
                    self.slots.get(&key).map(|s| s.root.as_str()).unwrap_or("")
                } else {
                    raw_root.as_str()
                };
                let full = absolute_path(root, path);
                let line = msg.get("line").and_then(Value::as_u64).unwrap_or(1);
                // open-location 的行号是 0 基的。
                let _ = host::open_location(&full, line.saturating_sub(1) as u32, 0);
            }
            "setExclude" => {
                if let Some(v) = msg.get("value").and_then(Value::as_str) {
                    if let Some(slot) = self.slots.get_mut(&key) {
                        slot.state.exclude = Some(v.to_string());
                    }
                    self.save(&key);
                    self.scan(ctx, client_id);
                }
            }
            "resetExclude" => {
                if let Some(slot) = self.slots.get_mut(&key) {
                    slot.state.exclude = None;
                }
                self.save(&key);
                self.scan(ctx, client_id);
            }
            _ => {}
        }
    }
}

fn friendly(e: Error) -> String {
    match e {
        Error::Denied(_) => {
            "缺少 project.read 权限，请在 Settings › Plugins › Statistic 代码统计 里开启授权"
                .to_string()
        }
        Error::NotFound(_) => "项目已关闭，或文件不可读".to_string(),
        other => format!("统计失败：{other}"),
    }
}

/// 项目树标记的悬停说明：一行说清「为什么它被标了」。
fn decorate_tooltip(row: &FileRow) -> String {
    let mut bits = vec![
        format!("{} 行", group_number(row.total)),
        format!("圈复杂度 {}", row.cc),
    ];
    if row.max_fn > 0 {
        bits.push(format!("最长函数 {} 行 @L{}", row.max_fn, row.fn_line));
    }
    if row.depth > 0 {
        bits.push(format!("嵌套 {}", row.depth));
    }
    if row.todos > 0 {
        bits.push(format!("TODO {}", row.todos));
    }
    format!("{}｜风险 {}｜{}", row.path, row.score, bits.join(" · "))
}

/// 项目树里跟在文件名后面的那一行：短到不挤占同级文件，又能直接看出该不该点进去。
/// 最多 200 字符（宿主上限），这里实际长度远小于它。
fn file_note(row: &FileRow) -> String {
    let mut bits = vec![format!("{} 行", group_number(row.total)), format!("CC {}", row.cc)];
    if row.max_fn > 0 {
        bits.push(format!("max {} 行", row.max_fn));
    }
    bits.join(" · ")
}

impl Plugin for Statistic {
    fn run_command(
        &mut self,
        id: &str,
        ctx: &Invocation,
        _arg: Option<&str>,
    ) -> Result<Option<String>, Error> {
        let (key, raw_root) = resolve_root(ctx);
        self.ensure_loaded(&key, &raw_root);
        match id {
            "refresh" => {
                self.scan(ctx, None);
                Ok(None)
            }
            "switch-group" => {
                if let Some(slot) = self.slots.get_mut(&key) {
                    slot.state.group = match slot.state.group.as_str() {
                        "language" => "directory",
                        "directory" => "file",
                        _ => "language",
                    }
                    .to_string();
                }
                self.save(&key);
                self.push(&key, None);
                Ok(None)
            }
            "clear-cache" => {
                if let Some(slot) = self.slots.get_mut(&key) {
                    slot.state.report = None;
                }
                self.save(&key);
                self.scan(ctx, None);
                Ok(None)
            }
            // 编辑器里函数左侧那个按钮带着文件路径进来（API 1.14 的 hover-actions）。
            // 面板切到「文件」维度并把这一行滚出来，比只把面板拉到前面有用。
            "focus-file" => {
                let path = _arg.unwrap_or("");
                if !path.is_empty() {
                    if let Some(slot) = self.slots.get_mut(&key) {
                        slot.state.group = "file".to_string();
                        slot.state.sort = "risk".to_string();
                    }
                    self.save(&key);
                }
                self.push(&key, None);
                let _ = host::reveal_view(VIEW);
                if !path.is_empty() {
                    let root = if raw_root.is_empty() {
                        self.slots.get(&key).map(|s| s.root.as_str()).unwrap_or("")
                    } else {
                        raw_root.as_str()
                    };
                    let rel = if root.is_empty() {
                        path.to_string()
                    } else {
                        relative_path(root, path)
                    };
                    let _ = host::post_view_message(
                        VIEW,
                        &json!({ "type": "focus", "projectRoot": key, "path": rel }).to_string(),
                    );
                }
                Ok(None)
            }
            other => Err(Error::NotFound(format!("command {other}"))),
        }
    }
}

impl Views for Statistic {
    fn render(
        &mut self,
        _view: &str,
        _viewport: Option<Viewport>,
        _ctx: &Invocation,
    ) -> Result<View, Error> {
        // 声明了 web view，真正的界面由 web/index.html 画。
        Ok(View::message("正在加载统计结果…"))
    }

    fn handle(&mut self, _view: &str, event: ViewEvent, ctx: &Invocation) -> Result<(), Error> {
        if let ViewEvent::Message(text) = event {
            self.on_message(&text, ctx);
        }
        Ok(())
    }
}

// 一个插件同时实现多个可选导出：视图在本体里，编辑器三件套与项目树分组各自注册。
// 宿主只调用 plugin.toml 里声明过的 kinds，所以这里全注册也不会多出行为。
register_plugin!(
    Statistic,
    views,
    inlay_hints,
    hover_actions,
    diagnostics,
    project_view
);

#[cfg(test)]
mod tests {
    use super::*;

    fn test_plugin_for(key: &str) -> Statistic {
        let mut slots = BTreeMap::new();
        slots.insert(
            key.to_string(),
            ProjectSlot {
                root: key.to_string(),
                loaded: true,
                ..ProjectSlot::default()
            },
        );
        Statistic { slots }
    }

    #[test]
    fn bad_saved_values_are_normalized() {
        let s = State {
            group: "nonsense".into(),
            sort: "nonsense".into(),
            ..State::default()
        }
        .normalize();
        assert_eq!(s.group, "language");
        assert_eq!(s.sort, "lines");
    }

    #[test]
    fn snapshot_shape_is_stable() {
        let _host = openidea_plugin::mock::MockHost::install();
        let plugin = test_plugin_for("/project");
        let v = plugin.snapshot("/project", Some("c1"));
        assert_eq!(v["type"], "snapshot");
        assert_eq!(v["projectRoot"], "/project");
        assert_eq!(v["clientId"], "c1");
        assert!(v["report"].is_null());
        assert_eq!(v["group"], "language");
        assert_eq!(v["sort"], "lines");
        assert_eq!(v["busy"], false);
        assert_eq!(v["maxFiles"], MAX_FILES);
    }

    #[test]
    fn switching_group_is_persisted() {
        let host = openidea_plugin::mock::MockHost::install();
        host.set_project_root(Some("/project"));
        let mut plugin = test_plugin_for("/project");
        plugin.on_message(
            r#"{"type":"setGroup","value":"directory","clientId":"c1"}"#,
            &host.invocation(),
        );
        assert_eq!(plugin.slots["/project"].state.group, "directory");
        let saved = host::storage::get(&storage_key("/project"))
            .unwrap()
            .unwrap();
        let back: State = serde_json::from_str(&saved).unwrap();
        assert_eq!(back.group, "directory");
    }

    #[test]
    fn unknown_view_messages_are_ignored() {
        let host = openidea_plugin::mock::MockHost::install();
        host.set_project_root(Some("/project"));
        let mut plugin = test_plugin_for("/project");
        plugin.on_message("not json", &host.invocation());
        plugin.on_message(r#"{"type":"unknown"}"#, &host.invocation());
        assert_eq!(plugin.slots["/project"].state.group, "language");
    }

    fn prefs_with_decorations(on: bool) -> Prefs {
        Prefs {
            excludes: Vec::new(),
            max_file_bytes: 1024,
            include_hidden: false,
            show_status_bar: true,
            decorate_tree: on,
            file_notes: on,
            line_annotations: on,
            limits: scan::Limits::default(),
            ..Prefs::default_for_test()
        }
    }

    fn row(path: &str, score: u32) -> FileRow {
        FileRow {
            path: path.to_string(),
            lang: "Rust".to_string(),
            total: 900,
            code: 820,
            comment: 40,
            bytes: 30_000,
            cc: 40,
            depth: 5,
            max_fn: 120,
            fn_line: 12,
            todos: 4,
            score,
        }
    }

    #[test]
    fn only_high_risk_files_get_a_tree_badge() {
        let host = openidea_plugin::mock::MockHost::install();
        host.set_project_root(Some("/project"));
        let plugin = test_plugin_for("/project");
        let report = Report {
            file_rows: vec![
                row("src/a.rs", 80),
                row("src/b.rs", 20),
                row("src/c.rs", 50),
            ],
            ..Report::default()
        };
        plugin.apply_decorations(
            "/project",
            "/project",
            &report,
            &prefs_with_decorations(true),
        );

        let marks = host.file_decorations();
        assert_eq!(marks.len(), 2);
        let bad = marks
            .get(&(decoration_set("/project"), "/project/src/a.rs".to_string()))
            .expect("a.rs 应该被标记");
        assert_eq!(bad.badge.as_deref(), Some("!!"));
        assert_eq!(bad.style, "error");
        assert!(bad.tooltip.as_deref().unwrap_or("").contains("圈复杂度 40"));
    }

    #[test]
    fn decorations_can_be_switched_off_and_are_cleared() {
        let host = openidea_plugin::mock::MockHost::install();
        host.set_project_root(Some("/project"));
        let plugin = test_plugin_for("/project");
        let report = Report {
            file_rows: vec![row("src/a.rs", 80)],
            ..Report::default()
        };
        plugin.apply_decorations(
            "/project",
            "/project",
            &report,
            &prefs_with_decorations(true),
        );
        assert_eq!(host.file_decorations().len(), 1);
        // 关掉开关后要连上一次的标记一起清掉。
        plugin.apply_decorations(
            "/project",
            "/project",
            &report,
            &prefs_with_decorations(false),
        );
        assert!(host.file_decorations().is_empty());
    }

    #[test]
    fn file_notes_show_lines_and_complexity_without_a_badge() {
        let host = openidea_plugin::mock::MockHost::install();
        host.set_project_root(Some("/project"));
        let plugin = test_plugin_for("/project");
        let report = Report {
            file_rows: vec![row("src/a.rs", 80), row("src/b.rs", 20)],
            ..Report::default()
        };
        plugin.apply_file_notes(
            "/project",
            "/project",
            &report,
            &prefs_with_decorations(true),
        );

        let notes = host.file_notes();
        // 低风险文件不加备注，否则整棵树都是字。
        assert_eq!(notes.len(), 1);
        let (text, tip) = notes
            .get(&(note_set("/project"), "/project/src/a.rs".to_string()))
            .expect("高风险文件应该有备注");
        assert!(text.contains("行"), "备注要说明行数：{text}");
        assert!(text.contains("CC 40"), "备注要带圈复杂度：{text}");
        assert!(text.chars().count() <= 200, "宿主上限 200 字符");
        assert!(tip.as_deref().unwrap_or("").contains("风险 80"));
    }

    #[test]
    fn file_notes_follow_their_own_switch() {
        let host = openidea_plugin::mock::MockHost::install();
        host.set_project_root(Some("/project"));
        let plugin = test_plugin_for("/project");
        let report = Report {
            file_rows: vec![row("src/a.rs", 80)],
            ..Report::default()
        };
        plugin.apply_file_notes(
            "/project",
            "/project",
            &report,
            &prefs_with_decorations(true),
        );
        assert_eq!(host.file_notes().len(), 1);

        // 关掉备注只清备注，不动徽标那个 set。
        plugin.apply_decorations(
            "/project",
            "/project",
            &report,
            &prefs_with_decorations(true),
        );
        plugin.apply_file_notes(
            "/project",
            "/project",
            &report,
            &prefs_with_decorations(false),
        );
        assert!(host.file_notes().is_empty());
        assert_eq!(host.file_decorations().len(), 1);
    }

    #[test]
    fn line_annotations_skip_low_risk_and_can_be_cleared() {
        let host = openidea_plugin::mock::MockHost::install();
        let report = Report {
            file_rows: vec![row("src/a.rs", 80), row("src/b.rs", 20)],
            ..Report::default()
        };

        annotate::apply("/project", &report.file_rows, true);
        // 只有高风险的那个文件会被标注。
        assert_eq!(host.markdown_decorations().len(), 1, "低风险文件不该有行尾标注");

        annotate::apply("/project", &report.file_rows, false);
        assert!(host.markdown_decorations().is_empty(), "关掉后要清干净");
    }

    #[test]
    fn clicking_a_file_opens_the_right_line() {
        let host = openidea_plugin::mock::MockHost::install();
        host.set_project_root(Some("/project"));
        let mut plugin = test_plugin_for("/project");
        plugin.on_message(
            r#"{"type":"openFile","path":"src/a.rs","line":12}"#,
            &host.invocation(),
        );
        plugin.on_message(
            r#"{"type":"openFile","path":"","line":1}"#,
            &host.invocation(),
        );
        assert_eq!(
            host.opened_locations(),
            vec![("/project/src/a.rs".to_string(), 11, 0)]
        );
    }

    #[test]
    fn scans_invoking_window_project_independently() {
        let host = openidea_plugin::mock::MockHost::install();
        host.add_file("/project-a/src/a.rs", "fn a() {}\nfn a2() {}\n");
        host.add_file("/project-b/src/b.rs", "fn b() {}\n");

        let mut plugin = Statistic::default();

        host.set_project_root(Some("/project-a"));
        host.add_project("/project-b");
        plugin.on_message(r#"{"type":"init","clientId":"win-a"}"#, &host.invocation());

        host.set_project_root(Some("/project-b"));
        plugin.on_message(r#"{"type":"init","clientId":"win-b"}"#, &host.invocation());

        let rep_a = plugin.slots["/project-a"].state.report.as_ref().unwrap();
        let rep_b = plugin.slots["/project-b"].state.report.as_ref().unwrap();
        assert_eq!(rep_a.project, "project-a");
        assert_eq!(rep_a.lines.total, 2);
        assert_eq!(rep_b.project, "project-b");
        assert_eq!(rep_b.lines.total, 1);

        assert!(
            host::storage::get(&storage_key("/project-a"))
                .unwrap()
                .is_some()
        );
        assert!(
            host::storage::get(&storage_key("/project-b"))
                .unwrap()
                .is_some()
        );

        let msgs = host.view_messages();
        let last_msg: Value = serde_json::from_str(&msgs.last().unwrap().1).unwrap();
        assert_eq!(last_msg["projectRoot"], "/project-b");
        assert_eq!(last_msg["clientId"], "win-b");
        assert_eq!(last_msg["report"]["project"], "project-b");
    }

    #[test]
    fn decorations_are_isolated_per_project() {
        let host = openidea_plugin::mock::MockHost::install();
        let plugin = Statistic::default();
        let rep_a = Report {
            file_rows: vec![row("src/a.rs", 80)],
            ..Report::default()
        };
        let rep_b = Report {
            file_rows: vec![row("src/b.rs", 80)],
            ..Report::default()
        };

        host.set_project_root(Some("/project-a"));
        plugin.apply_decorations(
            "/project-a",
            "/project-a",
            &rep_a,
            &prefs_with_decorations(true),
        );

        host.set_project_root(Some("/project-b"));
        plugin.apply_decorations(
            "/project-b",
            "/project-b",
            &rep_b,
            &prefs_with_decorations(true),
        );

        let marks = host.file_decorations();
        assert_eq!(marks.len(), 2);
        assert!(marks.contains_key(&(
            decoration_set("/project-a"),
            "/project-a/src/a.rs".to_string(),
        )));
        assert!(marks.contains_key(&(
            decoration_set("/project-b"),
            "/project-b/src/b.rs".to_string(),
        )));

        // 关闭 project-b 装饰或重扫 project-b 时，不能误清 project-a 的徽标。
        plugin.apply_decorations(
            "/project-b",
            "/project-b",
            &rep_b,
            &prefs_with_decorations(false),
        );
        let marks_after = host.file_decorations();
        assert_eq!(marks_after.len(), 1);
        assert!(marks_after.contains_key(&(
            decoration_set("/project-a"),
            "/project-a/src/a.rs".to_string(),
        )));
    }

    #[test]
    fn open_file_resolves_relative_path_against_invoking_project() {
        let host = openidea_plugin::mock::MockHost::install();
        host.set_project_root(Some("/project-b"));
        let mut plugin = Statistic::default();
        plugin.on_message(
            r#"{"type":"openFile","path":"src/b.rs","line":5,"clientId":"win-b"}"#,
            &host.invocation(),
        );
        assert_eq!(
            host.opened_locations(),
            vec![("/project-b/src/b.rs".to_string(), 4, 0)]
        );
    }

    #[test]
    fn switch_group_command_isolates_projects() {
        let host = openidea_plugin::mock::MockHost::install();
        let mut plugin = Statistic::default();

        host.set_project_root(Some("/project-a"));
        plugin
            .run_command("switch-group", &host.invocation(), None)
            .unwrap();

        host.set_project_root(Some("/project-b"));
        plugin.on_message(
            r#"{"type":"setSort","value":"code","clientId":"win-b"}"#,
            &host.invocation(),
        );

        assert_eq!(plugin.slots["/project-a"].state.group, "directory");
        assert_eq!(plugin.slots["/project-b"].state.group, "language");
        assert_eq!(plugin.slots["/project-b"].state.sort, "code");
    }

    #[test]
    fn file_notes_and_line_annotations_are_isolated_per_project() {
        let host = openidea_plugin::mock::MockHost::install();
        let plugin = Statistic::default();
        let rep_a = Report {
            file_rows: vec![row("src/a.rs", 80)],
            ..Report::default()
        };
        let rep_b = Report {
            file_rows: vec![row("src/b.rs", 80)],
            ..Report::default()
        };

        host.set_project_root(Some("/project-a"));
        plugin.apply_file_notes(
            "/project-a",
            "/project-a",
            &rep_a,
            &prefs_with_decorations(true),
        );
        host.set_project_root(Some("/project-b"));
        plugin.apply_file_notes(
            "/project-b",
            "/project-b",
            &rep_b,
            &prefs_with_decorations(true),
        );
        assert_eq!(host.file_notes().len(), 2);

        plugin.apply_file_notes(
            "/project-b",
            "/project-b",
            &rep_b,
            &prefs_with_decorations(false),
        );
        assert_eq!(host.file_notes().len(), 1);
        assert!(host.file_notes().contains_key(&(
            note_set("/project-a"),
            "/project-a/src/a.rs".to_string(),
        )));

        host.set_project_root(Some("/project-a"));
        annotate::apply("/project-a", &rep_a.file_rows, true);
        host.set_project_root(Some("/project-b"));
        annotate::apply("/project-b", &rep_b.file_rows, true);
        assert_eq!(host.markdown_decorations().len(), 2);

        annotate::apply("/project-b", &rep_b.file_rows, false);
        assert_eq!(host.markdown_decorations().len(), 1);
    }
}
