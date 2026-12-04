//! 在编辑器里给高风险文件的行尾挂一条标注（Plugin API 1.16 的 Markdown 悬停卡）。
//!
//! 项目树只能告诉你「这个文件有问题」，看不到问题在哪一行。这里把最长函数的
//! 起始行标出来，鼠标停上去是一张 Markdown 卡片，写清行数、圈复杂度、嵌套深度
//! 和 TODO 数。数据全部来自上一次扫描的结果，不额外读文件。
//!
//! 只读项目文件（`project.read`），不写、不联网。

use openidea_plugin::{MarkdownDecoration, Position, Range, host};

use crate::scan::{FileRow, HIGH_RISK, group_number};

/// 与徽标、备注分开的 set，互不覆盖。
pub const SET: &str = "jiusi.statistic.lines";

/// 给一批文件挂行尾标注。`root` 是项目根，用来拼绝对路径。
pub fn apply(root: &str, rows: &[FileRow], enabled: bool) {
    let set_id = crate::scoped_id(SET, &crate::normalize_root(root));
    let _ = host::clear_decorations(&set_id);
    if !enabled || rows.is_empty() {
        return;
    }
    for row in rows.iter().filter(|r| r.score >= HIGH_RISK).take(40) {
        let path = join(root, &row.path);
        let items = vec![decoration(row)];
        let _ = host::set_markdown_decorations(&path, &set_id, &items);
    }
}

fn join(root: &str, rel: &str) -> String {
    format!(
        "{}/{}",
        root.trim_end_matches(['/', '\\']),
        rel.trim_start_matches('/')
    )
}

fn decoration(row: &FileRow) -> MarkdownDecoration {
    // 行号是 0 基的；最长函数的起始行来自扫描结果，最小钳到 0。
    let line = row.fn_line.saturating_sub(1);
    MarkdownDecoration {
        range: Range::new(Position::new(line, 0), Position::new(line, 0)),
        style: if row.score >= 70 { "error" } else { "warning" }.to_string(),
        hover: Some(format!("风险 {} · {} 行 · CC {}", row.score, row.total, row.cc)),
        after: Some(format!("⚠ CC {}", row.cc)),
        markdown_hover: Some(card(row)),
    }
}

/// 悬停卡片：先给结论，再给证据。
fn card(row: &FileRow) -> String {
    let mut md = format!(
        "**{}**\n\n风险分 **{}**／100 · 共 **{}** 行 · 圈复杂度 **{}**\n\n",
        row.path,
        row.score,
        group_number(row.total),
        row.cc
    );
    if row.max_fn > 0 {
        md.push_str(&format!(
            "- 最长函数 **{} 行**，从第 {} 行开始\n",
            row.max_fn, row.fn_line
        ));
    }
    if row.depth > 0 {
        md.push_str(&format!("- 嵌套深度 **{}** 层\n", row.depth));
    }
    if row.todos > 0 {
        md.push_str(&format!("- 待办 **{}** 条\n", row.todos));
    }
    md.push_str("\n在 Statistic 面板里点这一行可以直接跳过去。");
    md
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row() -> FileRow {
        FileRow {
            path: "src/big.rs".to_string(),
            lang: "Rust".to_string(),
            total: 1204,
            code: 900,
            comment: 80,
            bytes: 40_000,
            cc: 37,
            depth: 5,
            max_fn: 96,
            fn_line: 42,
            todos: 3,
            score: 80,
        }
    }

    #[test]
    fn decoration_points_at_the_longest_function() {
        let d = decoration(&row());
        // fn_line 是 1 基，装饰用 0 基。
        assert_eq!(d.range.start.line, 41);
        assert_eq!(d.range.end.line, 41);
        assert_eq!(d.style, "error");
        assert_eq!(d.after.as_deref(), Some("⚠ CC 37"));
    }

    #[test]
    fn card_carries_the_evidence() {
        let md = card(&row());
        assert!(md.contains("风险分 **80**"));
        assert!(md.contains("**96 行**"));
        assert!(md.contains("第 42 行"));
        assert!(md.contains("嵌套深度 **5**"));
        assert!(md.contains("待办 **3**"));
    }

    #[test]
    fn path_join_handles_both_separators() {
        assert_eq!(join("/p/", "/a/b.rs"), "/p/a/b.rs");
        assert_eq!(join("/p", "a/b.rs"), "/p/a/b.rs");
    }
}
