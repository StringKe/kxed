use super::AppLink;

pub(super) struct SwitcherTree<'a> {
    pub(super) categories: Vec<CategorySection<'a>>,
    pub(super) has_categories: bool,
    pub(super) has_folders: bool,
}

pub(super) struct CategorySection<'a> {
    pub(super) name: Option<&'a str>,
    pub(super) entries: Vec<CategoryEntry<'a>>,
    pub(super) total_items: usize,
}

pub(super) enum CategoryEntry<'a> {
    App(&'a AppLink),
    Folder(AppFolder<'a>),
}

pub(super) struct AppFolder<'a> {
    pub(super) key: String,
    pub(super) name: &'a str,
    pub(super) items: Vec<&'a AppLink>,
    pub(super) has_active: bool,
}

struct CategoryBucket<'a> {
    name: Option<&'a str>,
    first_seen: usize,
    min_order: i32,
    items: Vec<(usize, &'a AppLink)>,
}

struct FolderBucket<'a> {
    name: &'a str,
    first_seen: usize,
    min_order: i32,
    items: Vec<(usize, &'a AppLink)>,
}

enum RawEntry<'a> {
    App(i32, usize, &'a AppLink),
    Folder(FolderBucket<'a>),
}

impl RawEntry<'_> {
    fn sort_key(&self) -> (i32, usize) {
        match self {
            Self::App(order, idx, _) => (*order, *idx),
            Self::Folder(folder) => (folder.min_order, folder.first_seen),
        }
    }
}

pub(super) fn build_tree(apps: &[AppLink]) -> SwitcherTree<'_> {
    let mut buckets: Vec<CategoryBucket<'_>> = Vec::new();
    let mut has_categories = false;
    let mut has_folders = false;

    for (idx, app) in apps.iter().enumerate() {
        let cat = app.category_text();
        if cat.is_some() {
            has_categories = true;
        }
        if app.parent_text().is_some() {
            has_folders = true;
        }
        if let Some(bucket) = buckets.iter_mut().find(|b| b.name == cat) {
            bucket.min_order = bucket.min_order.min(app.sort_order());
            bucket.items.push((idx, app));
        } else {
            buckets.push(CategoryBucket {
                name: cat,
                first_seen: idx,
                min_order: app.sort_order(),
                items: vec![(idx, app)],
            });
        }
    }

    buckets.sort_by_key(|b| (b.min_order, b.first_seen));

    let mut categories: Vec<CategorySection<'_>> = buckets
        .into_iter()
        .enumerate()
        .map(|(cat_idx, bucket)| build_category(cat_idx, bucket))
        .collect();

    flatten_single_root_folder(&mut categories, &mut has_categories, &mut has_folders);

    SwitcherTree {
        categories,
        has_categories,
        has_folders,
    }
}

fn flatten_single_root_folder(
    categories: &mut [CategorySection<'_>],
    has_categories: &mut bool,
    has_folders: &mut bool,
) {
    let [section] = categories else {
        return;
    };
    if section.entries.len() != 1 || !matches!(section.entries[0], CategoryEntry::Folder(_)) {
        return;
    }
    let Some(CategoryEntry::Folder(folder)) = section.entries.pop() else {
        return;
    };
    if section.name.is_none() {
        section.name = Some(folder.name);
        *has_categories = true;
    }
    section.entries = folder.items.into_iter().map(CategoryEntry::App).collect();
    *has_folders = false;
}

fn build_category<'a>(cat_idx: usize, bucket: CategoryBucket<'a>) -> CategorySection<'a> {
    let total_items = bucket.items.len();
    let mut direct: Vec<RawEntry<'a>> = Vec::new();
    let mut folders: Vec<FolderBucket<'a>> = Vec::new();

    for (idx, app) in bucket.items {
        if let Some(parent) = app.parent_text() {
            if let Some(folder) = folders.iter_mut().find(|f| f.name == parent) {
                folder.min_order = folder.min_order.min(app.sort_order());
                folder.items.push((idx, app));
            } else {
                folders.push(FolderBucket {
                    name: parent,
                    first_seen: idx,
                    min_order: app.sort_order(),
                    items: vec![(idx, app)],
                });
            }
        } else {
            direct.push(RawEntry::App(app.sort_order(), idx, app));
        }
    }

    let mut raw_entries = direct;
    raw_entries.extend(folders.into_iter().map(RawEntry::Folder));
    raw_entries.sort_by_key(RawEntry::sort_key);

    let entries = raw_entries
        .into_iter()
        .enumerate()
        .map(|(entry_idx, entry)| match entry {
            RawEntry::App(_, _, app) => CategoryEntry::App(app),
            RawEntry::Folder(mut folder) => {
                folder
                    .items
                    .sort_by_key(|(idx, app)| (app.sort_order(), *idx));
                let has_active = folder.items.iter().any(|(_, app)| app.is_active());
                let items = folder.items.into_iter().map(|(_, app)| app).collect();
                CategoryEntry::Folder(AppFolder {
                    key: format!("folder-{cat_idx}-{entry_idx}"),
                    name: folder.name,
                    items,
                    has_active,
                })
            }
        })
        .collect();

    CategorySection {
        name: bucket.name,
        entries,
        total_items,
    }
}
