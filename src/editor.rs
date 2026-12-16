//! 编辑器侧的单文件分析（内嵌提示 / 悬停按钮 / 实时诊断共用，Plugin API 1.3 起）。
//!
//! 和项目级统计完全是两条路径：
//!
//! * 项目级统计是「偶发、全量、可以慢」——`scan.rs` 把整个仓库读一遍。
//! * 这里的三个 provider 跑在**编辑路径**上：宿主给约 50 ms 预算，超时的结果
//!   直接丢掉，500 ms 还在跑就中断。所以只能看宿主给的 `range`（可见区域），
//!   而且必须只做一遍线性扫描，不做任何无界回溯。
//!
//! 三者共用 [`scan_functions`]：它按行扫一遍，认出函数声明、算出每个函数的
//! 分支数（近似圈复杂度）与跨度。内嵌提示取「每行一条」，悬停按钮取「声明行」，
//! 诊断再把跨度折算成严重度。

use crate::scan::Lang;

/// 一个被识别出来的函数。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FnInfo {
    /// 声明所在行，0 基（和 WIT 的 position 一致）。
    pub line: u32,
    /// 声明行的缩进（字节数），用来判断函数属于哪个嵌套层级。
    pub indent: usize,
    /// 函数名，取不到的留空。
    pub name: String,
    /// 函数体最后一行，0 基；单行函数等于 `line`。
    pub end_line: u32,
    /// 跨度：`end_line - line + 1`。
    pub span: u32,
    /// 圈复杂度近似 = 1 + 函数体内的分支关键字数。
    pub cc: u32,
    /// 函数体内的最大括号深度（相对声明行）。
    pub depth: u32,
}

/// 单次扫描的结果上限。防一手「一个 20 万行的压缩文件」把预算吃光。
const MAX_FUNCS: usize = 400;

/// 在 `text` 里认出所有函数，只把声明行落在 `[first, last]` 内的留下来。
///
/// `first` / `last` 是 0 基行号（含两端），来自宿主给的可见 `range`。
/// 函数体即使越过 `last` 也会被完整算完，否则可见区底部的函数会被误判成「刚开个头」。
pub fn scan_functions(text: &str, lang: Lang, first: u32, last: u32) -> Vec<FnInfo> {
    let mut out = Vec::new();
    let mut open: Option<Open> = None;
    let mut in_block_comment = false;

    for (i, raw) in text.lines().enumerate() {
        let lineno = i as u32;
        let trimmed = raw.trim();

        // 块注释要跨行处理，否则注释掉的旧函数会被当成真函数。
        if skip_line(raw, lang, &mut in_block_comment) || trimmed.is_empty() {
            continue;
        }
        let code = strip_line_comment(raw, lang);
        if code.trim().is_empty() {
            continue;
        }

        // 先给「上一个还没闭合的函数」记账：分支数、深度、跨度。
        if let Some(f) = open.as_mut() {
            f.info.cc += count_branches(&code, lang);
            f.max_depth = f.max_depth.max(f.cur_depth);
            f.info.end_line = lineno;
            f.depth += brace_delta(&code);
            f.cur_depth = f.depth.max(0) as u32;
            if f.depth <= 0 {
                if let Some(mut done) = open.take() {
                    // 闭合行本身没有内容，跨度收到上一行。
                    done.info.end_line = lineno.saturating_sub(1).max(done.info.line);
                    out.push(done.finish());
                }
            }
        }

        if open.is_none() && looks_like_signature(&code, lang) {
            let indent = raw.len() - raw.trim_start().len();
            // 只关心可见区附近的声明：可见区上方 40 行内也留着，
            // 因为一个长函数可能从上面跨进来，底部函数缺了它会算错层级。
            if lineno + 40 >= first && lineno <= last {
                open = Some(Open::new(lineno, indent, name_of(&code, lang), &code));
            }
        }

        if out.len() >= MAX_FUNCS {
            break;
        }
    }
    if let Some(done) = open.take() {
        out.push(done.finish());
    }
    // 收尾时统一按可见区过滤：范围外的只用来算层级，不往下传。
    out.retain(|f| f.line >= first && f.line <= last);
    out.truncate(MAX_FUNCS);
    out
}

struct Open {
    info: FnInfo,
    /// 当前括号深度，用来判断函数结束。
    depth: i32,
    /// 截至上一行的最大深度，收尾时写回 `info.depth`。
    max_depth: u32,
    /// 本行处理完之后的深度，供下一行比较。
    cur_depth: u32,
    body_indent: usize,
}

impl Open {
    fn new(line: u32, indent: usize, name: String, code: &str) -> Self {
        let depth = brace_delta(code);
        Self {
            info: FnInfo {
                line,
                indent,
                name,
                end_line: line,
                span: 1,
                cc: 1,
                depth: 0,
            },
            depth,
            max_depth: depth.max(0) as u32,
            cur_depth: depth.max(0) as u32,
            body_indent: indent,
        }
    }

    fn finish(mut self) -> FnInfo {
        // 闭合行的内容（`}` 或空行）不算进跨度：`run() { ... }` 三行，不是四行。
        let last = self.info.end_line;
        let span = last.saturating_sub(self.info.line) + 1;
        self.info.span = span.max(1);
        self.info.depth = self.max_depth;
        self.info.indent = self.body_indent;
        self.info
    }
}

/// 括号净增量。字符串里的括号由调用方先剥掉。
fn brace_delta(code: &str) -> i32 {
    let mut d = 0;
    for ch in code.chars() {
        match ch {
            '{' => d += 1,
            '}' => d -= 1,
            '(' => d += 1,
            ')' => d -= 1,
            _ => {}
        }
    }
    d
}

/// 分支关键字计数（近似圈复杂度）。
fn count_branches(code: &str, lang: Lang) -> u32 {
    let mut n = 0;
    for (kw, _) in branches(lang) {
        n += count_word(code, kw);
    }
    n
}

/// 这些写法在函数体里出现一次就算一条分支。
fn branches(lang: Lang) -> &'static [(&'static str, ())] {
    match lang.name {
        "Rust" => &[("if", ()), ("for", ()), ("while", ()), ("match", ())],
        "Go" => &[("if", ()), ("for", ()), ("case", ())],
        "Python" | "Ruby" => &[("if", ()), ("elif", ()), ("for", ()), ("while", ()), ("except", ())],
        _ => &[
            ("if", ()),
            ("for", ()),
            ("while", ()),
            ("case", ()),
            ("catch", ()),
        ],
    }
}

/// 按标识符边界数 `word`：`if` 不能数到 `gift` 或 `notify` 里。
fn count_word(code: &str, word: &str) -> u32 {
    let bytes = code.as_bytes();
    let mut n = 0;
    let mut from = 0;
    while let Some(rel) = code[from..].find(word) {
        let at = from + rel;
        let before_ok = at == 0 || !is_ident(bytes[at - 1]);
        let after = at + word.len();
        let after_ok = after >= bytes.len() || !is_ident(bytes[after]);
        if before_ok && after_ok {
            n += 1;
        }
        from = at + word.len();
    }
    n
}

fn is_ident(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// 判断这一行是不是函数声明。比 `scan.rs` 的 `looks_like_fn_head` 更严一点：
/// 这里误判的代价是编辑器里多一个错的提示，比统计表里多一行难解释得多。
fn looks_like_signature(code: &str, lang: Lang) -> bool {
    let t = code.trim();
    if t.is_empty() || !t.contains('(') {
        return false;
    }
    // Rust 的 `fn`、Python 的 `def`、Java 常见修饰符都从这里过一遍。
    let head = t.trim_start_matches(|c: char| !c.is_alphanumeric() && c != '_');
    if head.is_empty() {
        return false;
    }
    let word: String = head
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect();
    let lower = word.to_ascii_lowercase();
    if lang.name == "Python" || lang.name == "Ruby" {
        return t.starts_with("def ") || t.starts_with("async def ") || t.starts_with("def\t");
    }
    if CONTROL.contains(&lower.as_str()) {
        return false;
    }
    let Some(close) = t.rfind(')') else {
        return false;
    };
    let tail = t[close + 1..].trim();
    tail.ends_with('{')
        || tail.starts_with(':')
        || tail.starts_with("throws")
        || tail.starts_with("->")
        || tail.starts_with("where")
        || tail == "{"
}

/// 出现在行首但不是函数声明的关键字。
const CONTROL: &[&str] = &[
    "if", "for", "while", "switch", "catch", "else", "try", "do", "return", "new", "throw", "case",
    "when", "synchronized", "using", "lock", "assert", "super", "this", "await", "yield", "typeof",
    "delete", "match", "select", "with", "print", "foreach", "unless",
];

/// 从签名里抠出函数名。取不到就返回空串，提示里就不写名字。
///
/// 难点在 Java 的 `public static <T> List<T> of(T a)`：`(` 前面是返回类型，
/// 名字还在更前面。做法是先切开参数列表，把前面的部分按空白拆成词，
/// 丢掉 `public` / `static` 这类修饰符，剩下的就是「名字 + 返回类型」，
/// 名字是两者里**靠后且在泛型之外**的那个。
fn name_of(code: &str, _lang: Lang) -> String {
    let t = code.trim();
    let Some(open) = t.find('(') else {
        return String::new();
    };
    let head = t[..open].trim_end();
    // 泛型参数里的空白会把词切碎（`Map<String, List<X>>`），先把尖括号整段抹掉再切词。
    let flat = strip_generics(head);
    let words: Vec<&str> = flat.split_whitespace().collect();
    for word in words.iter().rev() {
        let name = word
            .trim_matches(|c: char| !c.is_alphanumeric() && c != '_')
            .trim();
        if name.is_empty() {
            continue;
        }
        let lower = name.to_ascii_lowercase();
        if MODIFIERS.contains(&lower.as_str()) || name.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            continue;
        }
        return name.to_string();
    }
    String::new()
}

/// 把 `<...>` 整段删掉（含嵌套）。返回的是拼回去的字符串，只用于切词。
fn strip_generics(head: &str) -> String {
    let mut out = String::with_capacity(head.len());
    let mut depth = 0i32;
    for ch in head.chars() {
        match ch {
            '<' => depth += 1,
            '>' => {
                depth -= 1;
                if depth < 0 {
                    depth = 0;
                    out.push(ch);
                }
            }
            _ if depth > 0 => {}
            _ => out.push(ch),
        }
    }
    out
}

/// 不能当函数名的修饰符。
const MODIFIERS: &[&str] = &[
    "public", "private", "protected", "static", "final", "abstract", "synchronized", "native",
    "default", "async", "suspend", "inline", "override", "open", "internal", "sealed", "partial",
    "extern", "unsafe", "const", "pub", "fn", "def", "function", "fun", "void",
];

/// 整行是否属于注释 / 空行，块注释状态随之翻转。
fn skip_line(raw: &str, lang: Lang, in_block: &mut bool) -> bool {
    let t = raw.trim();
    if let Some((open, close)) = lang.block {
        if *in_block {
            if t.contains(close) {
                *in_block = false;
            }
            return true;
        }
        if t.starts_with(open) {
            if !t[open.len()..].contains(close) {
                *in_block = true;
            }
            return true;
        }
    }
    lang.line.iter().any(|m| t.starts_with(m))
}

/// 去掉行尾注释，顺便把字符串内容抹成空格，免得字符串里的 `{` 影响括号计数。
fn strip_line_comment(raw: &str, lang: Lang) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut chars = raw.char_indices().peekable();
    while let Some((i, ch)) = chars.next() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
                continue;
            }
            if ch == '\\' {
                escaped = true;
                continue;
            }
            if ch == q {
                quote = None;
            }
            continue;
        }
        if ch == '"' || ch == '\'' {
            quote = Some(ch);
            out.push(' ');
            continue;
        }
        if lang.line.iter().any(|m| raw[i..].starts_with(*m)) {
            break;
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use crate::scan::language_of;
    use super::*;

    fn java(text: &str) -> Vec<FnInfo> {
        scan_functions(text, language_of("a/A.java"), 0, u32::MAX)
    }

    #[test]
    fn finds_a_function_with_its_span_and_complexity() {
        let src = "\
class A {
    void small() {
        if (x) { return; }
    }
    int big(int a) {
        if (a > 0) {
            if (a > 1) { return a; }
            for (int i = 0; i < a; i++) {
                while (a > 2) { a--; }
            }
        }
        return 0;
    }
}";
        let found = java(src);
        assert_eq!(found.len(), 2, "应该认出两个函数：{found:?}");
        assert_eq!(found[0].name, "small");
        assert_eq!(found[0].line, 1);
        assert_eq!(found[0].cc, 2, "if 1 条分支 → CC 2");
        // 声明行 + 函数体一行，`}` 单独一行不算。
        assert_eq!(found[0].span, 2);
        assert_eq!(found[1].name, "big");
        assert_eq!(found[1].cc, 5, "if if for while → CC 5");
        assert_eq!(found[1].span, 8);
    }

    #[test]
    fn control_flow_lines_are_not_signatures() {
        let src = "\
void run() {
    if (ready) { go(); }
    for (int i = 0; i < 3; i++) { tick(); }
    while (busy) { wait(); }
    return call();
}";
        let found = java(src);
        assert_eq!(found.len(), 1, "只有 run 是声明：{found:?}");
        assert_eq!(found[0].name, "run");
    }

    #[test]
    fn a_commented_out_function_is_ignored() {
        let src = "\
/* old:
    void legacy() {
    }
*/
void fresh() {
}";
        let found = java(src);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "fresh");
    }

    #[test]
    fn braces_inside_strings_do_not_break_the_span() {
        let src = "\
void log() {
    System.out.println(\"a { b } c\");
    // 注释里的 { 也不算
}
void next() {
}";
        let found = java(src);
        assert_eq!(found.len(), 2, "{found:?}");
        assert_eq!(found[0].name, "log");
        assert_eq!(found[0].span, 3, "字符串与注释里的括号应被忽略");
        assert_eq!(found[1].name, "next");
    }

    #[test]
    fn keywords_inside_identifiers_are_not_branches() {
        let src = "void gift() {\n    notify();\n}";
        let found = java(src);
        assert_eq!(found[0].cc, 1, "gift / notify 不算 if");
    }

    #[test]
    fn python_functions_are_recognised() {
        let src = "\
def plain():
    return 1

async def with_loop(items):
    for item in items:
        if item:
            yield item
";
        let found = scan_functions(src, language_of("a/A.py"), 0, u32::MAX);
        assert_eq!(found.len(), 2, "{found:?}");
        assert_eq!(found[0].name, "plain");
        assert_eq!(found[1].name, "with_loop");
        assert!(found[1].cc >= 2, "for + if 至少两条分支");
    }

    #[test]
    fn only_declarations_inside_the_requested_range_are_returned() {
        let src = (0..50)
            .map(|i| format!("void f{i}() {{\n}}"))
            .collect::<Vec<_>>()
            .join("\n");
        let found = scan_functions(&src, language_of("a/A.java"), 40, 60);
        assert!(found.iter().all(|f| f.line >= 40), "{found:?}");
        assert!(found.len() <= MAX_FUNCS);
    }

    #[test]
    fn a_name_is_taken_from_before_the_arguments() {
        assert_eq!(name_of("public static <T> List<T> of(T a)", language_of("a/A.java")), "of");
        assert_eq!(name_of("fn parse(input: &str) -> u32 {", language_of("a/A.rs")), "parse");
    }

    #[test]
    fn rust_generics_do_not_swallow_the_name() {
        let src = "fn wrap<T: Clone>(x: T) -> T {\n    x\n}\nfn next() {\n}";
        let found = scan_functions(src, language_of("a/A.rs"), 0, u32::MAX);
        assert_eq!(found.len(), 2, "{found:?}");
        assert_eq!(found[0].name, "wrap");
    }
}
