//! 设置读取：设置面板给默认值，面板里改过的排除目录覆盖它。

use openidea_plugin::host;

use crate::scan::Limits;

pub const DEFAULT_EXCLUDES: &str = ".git,.idea,.vscode,node_modules,target,dist,build,out,bin,obj,vendor,.venv,venv,__pycache__,coverage,.gradle,.next,.nuxt,.cache";

pub const DEFAULT_MAX_BYTES: usize = 2 * 1024 * 1024;
const MAX_BYTES_CEILING: usize = 16 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prefs {
    pub excludes: Vec<String>,
    pub max_file_bytes: usize,
    pub include_hidden: bool,
    pub show_status_bar: bool,
    /// 是否在项目树上给高风险文件加标记。
    pub decorate_tree: bool,
    /// 是否在项目树文件名后显示一行备注（行数 · 圈复杂度 · 最长函数）。
    pub file_notes: bool,
    /// 是否在编辑器里给高风险文件的最长函数挂行尾标注（Markdown 悬停卡）。
    pub line_annotations: bool,
    /// 是否在每个函数声明后显示 `CC n` 内嵌提示（API 1.3）。
    pub inlay_hints: bool,
    /// 是否在函数声明行左侧显示可点的按钮（API 1.14）。
    pub hover_actions: bool,
    /// 是否把超标函数报成编辑器里的问题（API 1.3）。**默认关**。
    pub diagnostics: bool,
    /// 诊断报成警告（会进 Problems 计数）还是只做提示。
    pub diag_inline: bool,
    /// 嵌套多少层算「太深」，诊断用。
    pub diag_depth: u32,
    /// 是否在侧边栏图标上显示高风险文件数（API 1.21）。
    pub view_badge: bool,
    /// 是否在项目树里把高风险文件收拢到一个虚拟文件夹（API 1.21）。**默认关**。
    pub risk_group: bool,
    /// 复杂度 / 超长阈值的分母，同时决定风险分。
    pub limits: Limits,
}

impl Prefs {
    pub fn load() -> Self {
        let raw =
            host::setting_string("excludeDirs").unwrap_or_else(|| DEFAULT_EXCLUDES.to_string());
        let max = host::setting_number("maxFileBytes")
            .map(|n| (n as usize).clamp(1024, MAX_BYTES_CEILING))
            .unwrap_or(DEFAULT_MAX_BYTES);
        let limits = Limits {
            file_lines: number("warnFileLines", 50.0, 200_000.0, 800.0) as u64,
            fn_lines: number("warnFunctionLines", 5.0, 5_000.0, 60.0) as u32,
            complexity: number("warnComplexity", 1.0, 500.0, 15.0) as u32,
        };
        Self {
            excludes: parse_excludes(&raw),
            max_file_bytes: max,
            include_hidden: host::setting_bool("includeHidden").unwrap_or(false),
            show_status_bar: host::setting_bool("showStatusBar").unwrap_or(true),
            decorate_tree: host::setting_bool("decorateTree").unwrap_or(true),
            file_notes: host::setting_bool("fileNotes").unwrap_or(true),
            line_annotations: host::setting_bool("lineAnnotations").unwrap_or(true),
            inlay_hints: host::setting_bool("inlayHints").unwrap_or(true),
            hover_actions: host::setting_bool("hoverActions").unwrap_or(true),
            // 诊断默认关：理由见 providers.rs 顶部注释。
            diagnostics: host::setting_bool("diagnostics").unwrap_or(false),
            diag_inline: host::setting_bool("diagnosticsAsWarning").unwrap_or(true),
            diag_depth: number("diagnosticsDepth", 2.0, 20.0, 4.0) as u32,
            view_badge: host::setting_bool("viewBadge").unwrap_or(true),
            risk_group: host::setting_bool("riskGroup").unwrap_or(false),
            limits,
        }
    }

    /// 面板里改过排除目录就用面板的值；`None` 表示回到设置面板的默认值。
    pub fn with_override(mut self, raw: Option<&str>) -> Self {
        if let Some(value) = raw {
            self.excludes = parse_excludes(value);
        }
        self
    }

    /// 测试用的基线：和 `load()` 在「什么都没配」时的结果一致，但不碰宿主。
    #[cfg(test)]
    pub fn default_for_test() -> Self {
        Self {
            excludes: parse_excludes(DEFAULT_EXCLUDES),
            max_file_bytes: DEFAULT_MAX_BYTES,
            include_hidden: false,
            show_status_bar: true,
            decorate_tree: true,
            file_notes: true,
            line_annotations: true,
            inlay_hints: true,
            hover_actions: true,
            diagnostics: false,
            diag_inline: true,
            diag_depth: 4,
            view_badge: true,
            risk_group: false,
            limits: Limits::default(),
        }
    }
}

/// 读一个带上下限的数字设置，越界就夹紧，读不到就用默认值。
fn number(key: &str, min: f64, max: f64, fallback: f64) -> f64 {
    host::setting_number(key)
        .map(|n| n.clamp(min, max))
        .unwrap_or(fallback)
}

pub fn parse_excludes(raw: &str) -> Vec<String> {
    raw.split([',', ';', '\n'])
        .map(|s| s.trim().trim_matches('/').to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_messy_exclude_lists() {
        assert_eq!(
            parse_excludes(" node_modules, /Target/ ; .git\n\nvendor"),
            vec!["node_modules", "target", ".git", "vendor"]
        );
        assert!(parse_excludes("  ").is_empty());
    }

    #[test]
    fn override_replaces_only_excludes() {
        let _host = openidea_plugin::mock::MockHost::install();
        let base = Prefs {
            excludes: vec!["a".into()],
            max_file_bytes: 1234,
            include_hidden: true,
            show_status_bar: false,
            decorate_tree: false,
            file_notes: false,
            line_annotations: false,
            ..Prefs::default_for_test()
        };
        let over = base.clone().with_override(Some("b, c"));
        assert_eq!(over.excludes, vec!["b", "c"]);
        assert_eq!(over.max_file_bytes, 1234);
        assert!(over.include_hidden);
        assert!(!over.show_status_bar);
        assert_eq!(base.clone().with_override(None).excludes, vec!["a"]);
    }

    #[test]
    fn the_new_editor_features_are_opt_in_where_it_matters() {
        let _host = openidea_plugin::mock::MockHost::install();
        let p = Prefs::load();
        assert!(!p.diagnostics, "实时诊断必须默认关闭");
        assert!(!p.risk_group, "项目树分组用新接口，默认关闭");
        assert!(p.inlay_hints && p.hover_actions && p.view_badge, "只读的提示默认开");
    }
}
