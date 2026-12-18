use super::super::index::TreeIndex;
use super::super::search::TreeFilter;
use super::TreeNode;
use std::collections::BTreeSet;

fn forest(width: usize, depth: usize) -> Vec<TreeNode> {
    (0..width)
        .map(|branch| {
            let node = |level: usize| {
                let key = format!("{branch}/{level}");
                TreeNode::new(key.clone(), format!("条目 {key} İßΣ<&>"))
            };
            (0..depth - 1)
                .rev()
                .fold(node(depth - 1).leaf(), |child, level| {
                    node(level).children([child])
                })
        })
        .collect()
}

#[test]
fn search_opens_exactly_the_strict_ancestors_of_the_matches() {
    for width in 1..=4 {
        for depth in 1..=9 {
            let index = TreeIndex::new(&forest(width, depth));
            assert!(TreeFilter::new(&index, " \n\t").is_none());
            for term in [
                "条目", "1", "0/", "/3", "İ", "i\u{307}", "i", "\u{307}", "ßσ", "<&>", "absent",
            ] {
                let filter = TreeFilter::new(&index, term).unwrap();
                let matches: BTreeSet<_> = index
                    .order()
                    .iter()
                    .filter(|id| match term {
                        "i" | "\u{307}" | "absent" => false,
                        "1" | "0/" | "/3" => id.contains(term),
                        _ => true,
                    })
                    .collect();
                let parents: BTreeSet<_> =
                    matches.iter().flat_map(|id| index.ancestors(id)).collect();
                assert_eq!(filter.is_empty(), matches.is_empty());
                for id in index.order() {
                    assert_eq!(filter.opens(id), parents.contains(id), "{term} {id}");
                    assert_eq!(filter.is_match(id), matches.contains(id), "{term} {id}");
                    assert_eq!(
                        filter.shows(id, false),
                        parents.contains(id) || matches.contains(id)
                    );
                    assert!(filter.shows(id, true));
                }
            }
        }
    }
}

#[test]
fn highlights_cover_whole_source_characters_and_escape_the_label() {
    use super::render_with;
    use crate::sdui::{Tree, TreeState};

    let state = TreeState::new("files", [TreeNode::new("doc", "<İİ>&中中中").leaf()]);
    for (term, expected) in [
        ("i\u{307}", &["İ", "İ"][..]),
        ("中中", &["中中"]),
        ("<İ", &["&lt;İ"]),
    ] {
        let html = render_with(
            serde_json::json!({"$tree": {"files": {"search": term}}}),
            Tree::make(&state).searchable(),
        )
        .replace("<!--kx:t-->", "")
        .replace("<!--/kx:t-->", "");
        let marks: Vec<_> = html
            .split("<mark ")
            .skip(1)
            .map(|tag| {
                tag.split_once('>')
                    .unwrap()
                    .1
                    .split_once("</mark>")
                    .unwrap()
                    .0
            })
            .collect();
        assert_eq!(marks, expected, "{term}: {html}");
        assert!(html.contains("&gt;&amp;"));
    }
}

#[test]
#[ignore = "release 树搜索基准"]
fn bench_tree_search() {
    for (width, depth) in [(1, 16), (500, 4), (1, 500), (1, 2000)] {
        let index = TreeIndex::new(&forest(width, depth));
        for query in ["条目", "/499", "absent"] {
            let mut samples = Vec::new();
            for _ in 0..7 {
                let started = std::time::Instant::now();
                let filter = TreeFilter::new(std::hint::black_box(&index), query).unwrap();
                samples.push(started.elapsed().as_nanos());
                let opened = index.order().iter().filter(|id| filter.opens(id)).count();
                let matched = index
                    .order()
                    .iter()
                    .filter(|id| filter.is_match(id))
                    .count();
                let expected = match query {
                    "条目" => (width * (depth - 1), width * depth),
                    "/499" if depth >= 500 => (499 * width, width),
                    _ => (0, 0),
                };
                assert_eq!((opened, matched), expected);
            }
            samples.sort_unstable();
            println!(
                "SEARCH width={width} depth={depth} query={query} median_ns={}",
                samples[3]
            );
        }
    }
}
