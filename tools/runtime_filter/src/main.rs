//! Drop development-only Rust syntax without reformatting the runtime.
//! Parse complete items so nested blocks, comments, strings and macros are safe.
use std::{env, fs, ops::Range};
use syn::{
    spanned::Spanned,
    visit::{self, Visit},
    Attribute,
};

struct Filter<'s> {
    source: &'s str,
    cuts: Vec<Range<usize>>,
}

impl Filter<'_> {
    fn remove(&mut self, node: &impl Spanned, attrs: &[Attribute]) -> bool {
        for attr in attrs
            .iter()
            .filter(|a| a.path().is_ident("cfg") || a.path().is_ident("test"))
        {
            let code = &self.source[attr.span().byte_range()];
            let cfg: String = code.chars().filter(|c| !c.is_whitespace()).collect();
            match cfg.as_str() {
                "#[test]"
                | "#[cfg(test)]"
                | "#[cfg(all(test,windows))]"
                | "#[cfg(any(test,feature=\"test-support\"))]"
                | "#[cfg(any(test,feature=\"development\"))]"
                | "#[cfg(feature=\"development\")]" => {
                    self.cuts.push(node.span().byte_range());
                    return true;
                }
                "#[cfg(not(any(test,feature=\"development\")))]"
                | "#[cfg(not(feature=\"development\"))]" => {
                    self.cuts.push(attr.span().byte_range())
                }
                _ => {}
            }
        }
        false
    }
}

macro_rules! filter_nodes {
    ($($visit:ident: $kind:ident),* $(,)?) => {$(
        fn $visit(&mut self, node: &'ast syn::$kind) {
            if !self.remove(node, &node.attrs) { visit::$visit(self, node); }
        }
    )*};
}

impl<'ast> Visit<'ast> for Filter<'_> {
    filter_nodes! {
        visit_item_mod: ItemMod, visit_item_fn: ItemFn, visit_item_use: ItemUse,
        visit_item_struct: ItemStruct, visit_item_enum: ItemEnum, visit_item_impl: ItemImpl,
        visit_item_const: ItemConst, visit_impl_item_fn: ImplItemFn, visit_arm: Arm,
        visit_expr_for_loop: ExprForLoop, visit_expr_if: ExprIf, visit_expr_return: ExprReturn, visit_expr_path: ExprPath, visit_expr_call: ExprCall, visit_expr_field: ExprField, visit_expr_block: ExprBlock, visit_field: Field,
        visit_field_value: FieldValue, visit_stmt_macro: StmtMacro, visit_local: Local,
    }
}

fn project(source: &str) -> String {
    let file = syn::parse_file(source).expect("parse runtime input");
    let mut filter = Filter {
        source,
        cuts: vec![],
    };
    filter.visit_file(&file);
    let mut result = String::new();
    let mut cursor = 0;
    for mut cut in filter.cuts {
        // Field spans omit their comma. Preserve all unrelated bytes and comments.
        if source[cut.end..].starts_with(',') {
            cut.end += 1;
        }
        let line = source[..cut.start].rfind('\n').map_or(0, |p| p + 1);
        if line >= cursor
            && source[line..cut.start].trim().is_empty()
            && source[cut.end..].starts_with('\n')
        {
            cut.start = line;
            cut.end += 1;
        }
        result.push_str(&source[cursor..cut.start]);
        cursor = cut.end;
    }
    result.push_str(&source[cursor..]);
    syn::parse_file(&result).expect("valid runtime output");
    result
}

fn main() {
    // Only process copies in the staging directory supplied by the exporter.
    for path in env::args_os().skip(1) {
        let source = fs::read_to_string(&path).unwrap();
        fs::write(&path, project(&source)).unwrap();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn keeps_literals_and_runtime_code_after_inline_tests() {
        let source = r##"const LABEL: &str = "#[cfg(test)]";
#[test]
fn standalone() {}
#[cfg(test)]
mod hidden { #[test] fn nested() { println!("}}"); } }
#[cfg(feature = "development")]
fn dev() {}
#[cfg(not(feature = "development"))]
fn run() {}
"##;
        assert_eq!(
            super::project(source),
            "const LABEL: &str = \"#[cfg(test)]\";\nfn run() {}\n"
        );
    }
}
