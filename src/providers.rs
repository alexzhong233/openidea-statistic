//! 编辑器侧的三件套：内嵌提示、悬停按钮、实时诊断。
//!
//! 它们都建立在 [`crate::editor::scan_functions`] 之上，都跑在编辑路径上，
//! 所以共同遵守两条纪律：
//!
//! 1. **只看可见范围**。内嵌提示拿得到 `range`，就用它；悬停按钮和诊断拿不到，
//!    就设一个行数上限，超出部分不分析。
//! 2. **不做无界回溯**。所有匹配都是线性扫描，最坏情况也不至于卡死编辑器。
//!
//! 三者的开关都在设置里，其中诊断**默认关闭**——一打开老项目就满屏波浪线
//! 是很劝退的体验，宁可让人自己去开。

use openidea_plugin::diagnostics::{DiagnosticsProvider, Document};
use openidea_plugin::inlay_hints::{InlayHint, InlayHints, InlayKind};
use openidea_plugin::{
    Diagnostic, HoverAction, HoverActions, Position, Range, Severity, text,
};

use crate::editor::{FnInfo, scan_functions};
use crate::prefs::Prefs;
use crate::scan::{is_code, language_of};

/// 编辑器里最多分析这么多个函数，够看一屏还多。
const MAX_HINTS: usize = 200;
/// 悬停按钮和诊断看不到 `range`，用行数兜底：超过这个行数就不分析。
/// 取 3000 是因为典型的单文件都在这个量级以内，再大就该走面板统计了。
const MAX_LINES: usize = 3000;
/// 诊断里「太长」的宽松倍率：跨过 1.5 倍阈值才报 warning，避免刚好卡线就满屏。
const LOOSE: f32 = 1.5;

/// 一个文件的可见区域（0 基行号，含两端）。
fn visible_range(range: Range, line_count: u32) -> (u32, u32) {
    let first = range.start.line.min(line_count.saturating_sub(1));
    let last = range.end.line.min(line_count.saturating_sub(1)).max(first);
    (first, last)
}

fn line_count(doc: &Document) -> u32 {
    doc.text.lines().count().max(1) as u32
}

/// 值得分析的文档：是代码、不太长、开关打开。
fn functions_of(doc: &Document, prefs: &Prefs, first: u32, last: u32) -> Vec<FnInfo> {
    let lang = language_of(&doc.path);
    if !is_code(lang) || line_count(doc) as usize > MAX_LINES {
        return Vec::new();
    }
    let (first, last) = (
        first.min(line_count(doc).saturating_sub(1)),
        last.min(line_count(doc).saturating_sub(1)),
    );
    let mut found = scan_functions(&doc.text, lang, first, last);
    found.truncate(MAX_HINTS);
    let _ = prefs;
    found
}

// ------------------------------------------------------------------ 内嵌提示

/// 在每个函数声明后面直接写 `⟵ CC 12`（Plugin API 1.3 的 inlay-hints）。
///
/// 之所以挂在「声明」而不是函数体第一行：读代码时眼睛停在签名上，
/// 提示跟着签名走才不会被滚动的函数体带走。
pub fn hints(doc: &Document, range: Range, prefs: &Prefs) -> Vec<InlayHint> {
    if !prefs.inlay_hints {
        return Vec::new();
    }
    let (first, last) = visible_range(range, line_count(doc));
    let mut out = Vec::new();
    let lines: Vec<&str> = doc.text.lines().collect();
    for f in functions_of(doc, prefs, first, last) {
        let Some(raw) = lines.get(f.line as usize) else {
            continue;
        };
        // 放在签名行末尾：先剥掉行尾注释，再定位到行末。
        let code = raw.split("//").next().unwrap_or(raw).trim_end();
        let trimmed_len = code.trim_end().len();
        if trimmed_len == 0 {
            continue;
        }
        let position = text::position(&doc.text, byte_offset_of(doc, f.line, trimmed_len));
        let label = format!("CC {}", f.cc);
        let tooltip = format!(
            "{}{} · {} 行 · 圈复杂度 {}{}",
            if f.name.is_empty() { "函数" } else { &f.name },
            if f.name.is_empty() { "" } else { "()" },
            f.span,
            f.cc,
            if f.depth > 0 {
                format!(" · 嵌套 {}", f.depth)
            } else {
                String::new()
            }
        );
        out.push(
            InlayHint::new(position, label)
                .kind(InlayKind::Other)
                .tooltip(tooltip)
                .padding_left(),
        );
        if out.len() >= MAX_HINTS {
            break;
        }
    }
    out
}

/// 第 `line` 行第 `column` 个字节在全文里的字节偏移。
fn byte_offset_of(doc: &Document, line: u32, column: usize) -> usize {
    let mut at = 0;
    let mut seen = 0;
    for (i, ch) in doc.text.char_indices() {
        if seen == line {
            break;
        }
        if ch == '\n' {
            seen += 1;
            at = i + 1;
        }
    }
    (at + column).min(doc.text.len())
}

// ------------------------------------------------------------------ 悬停按钮

/// 在函数声明行的左侧空白区显示一个按钮，点了跳回面板看这个文件（API 1.14）。
///
/// 用 `when` 之外的默认行为：按钮只在自己那一行的左侧出现，不常显，
/// 所以不会在编辑器里留下视觉噪音。
pub fn actions(doc: &Document, prefs: &Prefs) -> Vec<HoverAction> {
    if !prefs.hover_actions {
        return Vec::new();
    }
    let total = line_count(doc);
    let mut out = Vec::new();
    for f in functions_of(doc, prefs, 0, total.saturating_sub(1)) {
        // 只在「值得点进去看」的函数上挂按钮：低复杂度的函数点开也没什么可看。
        if f.cc < prefs.limits.complexity.max(5) && f.span < prefs.limits.fn_lines * 2 {
            continue;
        }
        let name = if f.name.is_empty() {
            "这个函数".to_string()
        } else {
            format!("{}()", f.name)
        };
        out.push(HoverAction {
            line: f.line,
            start_line: f.line,
            end_line: f.line,
            icon: None,
            label: format!("CC {}", f.cc),
            tooltip: Some(format!(
                "{name}：{} 行、圈复杂度 {}。点击在面板里查看",
                f.span, f.cc
            )),
            command: "focus-file".to_string(),
            argument: Some(doc.path.clone()),
        });
    }
    out
}

// ------------------------------------------------------------------ 实时诊断

/// 把「超长函数 / 高复杂度 / 深嵌套」变成编辑器里的问题标记（API 1.3）。
///
/// 默认关。打开后也只报**明显**超标的：刚好卡在阈值上的不报，
/// 否则一个正常项目打开就有几百条 Problems，用户第一件事就是去关掉插件。
pub fn problems(doc: &Document, prefs: &Prefs) -> Vec<Diagnostic> {
    if !prefs.diagnostics {
        return Vec::new();
    }
    let limits = &prefs.limits;
    let mut out = Vec::new();
    for f in functions_of(doc, prefs, 0, line_count(doc).saturating_sub(1)) {
        let long = f.span as f32 >= limits.fn_lines as f32 * LOOSE;
        let complex = f.cc >= (limits.complexity as f32 * LOOSE) as u32;
        let deep = f.depth >= prefs.diag_depth;
        if !(long || complex) && !deep {
            continue;
        }
        // 有多个问题就报最严重的那条，一条函数只报一次，Problems 里不刷屏。
        let (severity, message) = if long && complex {
            (
                Severity::Warning,
                format!(
                    "{} 行、圈复杂度 {}，既长又复杂，建议拆",
                    f.span, f.cc
                ),
            )
        } else if long {
            (
                Severity::Warning,
                format!("函数体 {} 行，超过阈值 {} 行", f.span, limits.fn_lines),
            )
        } else if complex {
            (
                Severity::Warning,
                format!("圈复杂度 {}，超过阈值 {}", f.cc, limits.complexity),
            )
        } else {
            (
                Severity::Info,
                format!("嵌套 {} 层，建议提前返回", f.depth),
            )
        };
        let start = Position::new(f.line, 0);
        let end_line = f.end_line.min(f.line + 200);
        let end = Position::new(end_line, 0);
        let mut diagnostic = Diagnostic::new(
            Range::new(start, end),
            if prefs.diag_inline { severity } else { Severity::Info },
            message,
        );
        diagnostic.source = Some("Statistic".to_string());
        diagnostic.code = Some(if long { "long-function" } else if complex { "complex-function" } else { "deep-nesting" }.to_string());
        out.push(diagnostic);
    }
    out
}

// ------------------------------------------------------------ provider 实现

impl InlayHints for crate::Statistic {
    fn inlay_hints(&mut self, doc: &Document, range: Range) -> Vec<InlayHint> {
        hints(doc, range, &self.global_prefs())
    }
}

impl HoverActions for crate::Statistic {
    fn hover_actions(&mut self, doc: &Document) -> Vec<HoverAction> {
        actions(doc, &self.global_prefs())
    }
}

impl DiagnosticsProvider for crate::Statistic {
    fn diagnostics(&mut self, doc: &Document) -> Vec<Diagnostic> {
        problems(doc, &self.global_prefs())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::Limits;
    use openidea_plugin::text;

    const JAVA: &str = "\
public class A {
    void tiny() {
        if (x) { y(); }
    }

    public int busy(int a) {
        if (a > 0) {
            if (a > 1) { return a; }
            for (int i = 0; i < a; i++) {
                while (a > 2) { a--; }
            }
        }
        return 0;
    }
}";

    fn doc(text: &str) -> Document {
        Document {
            path: "/project/src/A.java".to_string(),
            language: "java".to_string(),
            version: 1,
            text: text.to_string(),
        }
    }

    fn prefs() -> Prefs {
        Prefs {
            inlay_hints: true,
            hover_actions: true,
            diagnostics: true,
            limits: Limits {
                file_lines: 800,
                fn_lines: 3,
                complexity: 3,
            },
            diag_depth: 4,
            diag_inline: true,
            ..Prefs::default_for_test()
        }
    }

    #[test]
    fn hints_sit_at_the_end_of_the_signature_line() {
        let d = doc(JAVA);
        let all = Range::new(Position::new(0, 0), Position::new(100, 0));
        let hints = hints(&d, all, &prefs());
        assert_eq!(hints.len(), 2, "{hints:?}");
        assert_eq!(hints[0].position.line, 1);
        assert_eq!(hints[0].label, "CC 2");
        assert_eq!(hints[1].label, "CC 5");
        assert!(hints[1].tooltip.as_deref().unwrap().contains("busy()"));
    }

    #[test]
    fn the_hint_switch_is_respected() {
        let d = doc(JAVA);
        let all = Range::new(Position::new(0, 0), Position::new(100, 0));
        let mut p = prefs();
        p.inlay_hints = false;
        assert!(hints(&d, all, &p).is_empty());
    }

    #[test]
    fn only_hints_in_the_visible_range_are_returned() {
        let d = doc(JAVA);
        let top = Range::new(Position::new(0, 0), Position::new(2, 0));
        let hints = hints(&d, top, &prefs());
        assert_eq!(hints.len(), 1, "只应返回 tiny：{hints:?}");
        assert_eq!(hints[0].label, "CC 2");
    }

    #[test]
    fn hover_actions_only_appear_on_functions_worth_opening() {
        let d = doc(JAVA);
        let actions = actions(&d, &prefs());
        assert_eq!(actions.len(), 1, "{actions:?}");
        assert_eq!(actions[0].line, 5);
        assert_eq!(actions[0].command, "focus-file");
    }

    #[test]
    fn diagnostics_report_one_problem_per_function() {
        let d = doc(JAVA);
        let found = problems(&d, &prefs());
        assert_eq!(found.len(), 1, "tiny 不超标，busy 只报一条：{found:?}");
        assert!(found[0].message.contains("圈复杂度"));
        assert_eq!(found[0].source.as_deref(), Some("Statistic"));
    }

    #[test]
    fn diagnostics_are_off_by_default() {
        let d = doc(JAVA);
        let mut p = prefs();
        p.diagnostics = false;
        assert!(problems(&d, &p).is_empty());
    }

    #[test]
    fn a_non_code_document_is_left_alone() {
        let d = Document {
            path: "/project/data.json".to_string(),
            language: "json".to_string(),
            version: 1,
            text: "{\"a\": {\"b\": 1}}".to_string(),
        };
        let all = Range::new(Position::new(0, 0), Position::new(10, 0));
        assert!(hints(&d, all, &prefs()).is_empty());
        assert!(problems(&d, &prefs()).is_empty());
    }

    #[test]
    fn byte_offsets_land_on_the_right_line() {
        let d = doc("a\nbb\nccc");
        assert_eq!(byte_offset_of(&d, 0, 1), 1);
        assert_eq!(byte_offset_of(&d, 1, 2), 4);
        assert_eq!(byte_offset_of(&d, 2, 3), 8);
        // 越界也不应 panic。
        assert!(byte_offset_of(&d, 99, 99) <= d.text.len());
    }

    #[test]
    fn a_multibyte_line_keeps_its_hint_position_valid() {
        let src = "void 中文() {\n    if (a) { b(); }\n}";
        let d = doc(src);
        let all = Range::new(Position::new(0, 0), Position::new(5, 0));
        let hints = hints(&d, all, &prefs());
        assert_eq!(hints.len(), 1);
        // 位置必须能反解回原文，否则宿主那侧会把提示画歪。
        let offset = text::offset(&d.text, hints[0].position).expect("position 应可反解");
        assert!(d.text[..offset].ends_with('{'));
    }
}
