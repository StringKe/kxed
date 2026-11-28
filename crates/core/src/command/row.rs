use super::Cell;

/// 表格的一行。日常写元组 `(id, name, queued)`，每格经 `Into<Cell>` 转换，不必逐格写 `Cell::from`；
/// 已经是 `Cell` 的一行写数组或 `Vec`。没有 `Into<Cell>` 的类型用 [`Cell::display`]，可空的格用 [`Cell::opt`]。
pub trait IntoRow {
    fn into_row(self) -> Vec<Cell>;
}

/// 数组只收 `Cell`：元素类型唯一，`[id.into(), name.into()]` 里的 `into()` 才推断得出目标类型。
impl<const N: usize> IntoRow for [Cell; N] {
    fn into_row(self) -> Vec<Cell> {
        self.into()
    }
}

impl<C: Into<Cell>> IntoRow for Vec<C> {
    fn into_row(self) -> Vec<Cell> {
        self.into_iter().map(Into::into).collect()
    }
}

macro_rules! tuple_rows {
    ($(($($cell:ident),+)),+ $(,)?) => {$(
        impl<$($cell: Into<Cell>),+> IntoRow for ($($cell,)+) {
            #[allow(non_snake_case)]
            fn into_row(self) -> Vec<Cell> {
                let ($($cell,)+) = self;
                vec![$($cell.into()),+]
            }
        }
    )+};
}

tuple_rows!(
    (A),
    (A, B),
    (A, B, C),
    (A, B, C, D),
    (A, B, C, D, E),
    (A, B, C, D, E, F),
    (A, B, C, D, E, F, G),
    (A, B, C, D, E, F, G, H),
    (A, B, C, D, E, F, G, H, I),
    (A, B, C, D, E, F, G, H, I, J),
    (A, B, C, D, E, F, G, H, I, J, K),
    (A, B, C, D, E, F, G, H, I, J, K, L),
);
