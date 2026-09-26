use serde::Serialize;

/// 成功レスポンス `{"data": ...}` (Java 版 `ApiResponse`)。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ApiResponse<T> {
    pub data: T,
}

impl<T> ApiResponse<T> {
    pub fn of(data: T) -> Self {
        Self { data }
    }
}

/// ページング付きの一覧 (Java 版 `PagedResponse`)。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PagedResponse<T> {
    pub data: Vec<T>,
    pub pagination: PaginationMeta,
}

impl<T> PagedResponse<T> {
    pub fn of(data: Vec<T>, page: i32, size: i32, total_elements: i64) -> Self {
        Self {
            data,
            pagination: PaginationMeta::of(page, size, total_elements),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PaginationMeta {
    pub page: i32,
    pub size: i32,
    pub total_elements: i64,
    pub total_pages: i32,
}

impl PaginationMeta {
    /// `totalPages = (int) Math.ceil((double) totalElements / size)`。
    /// Rust の `f64 as i32` は Java の `(int)` と同じく飽和し、NaN は 0 になる
    /// (size=0 で `Integer.MAX_VALUE`、total=0 かつ size=0 で 0)。
    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
    pub fn of(page: i32, size: i32, total_elements: i64) -> Self {
        let total_pages = (total_elements as f64 / f64::from(size)).ceil() as i32;
        Self {
            page,
            size,
            total_elements,
            total_pages,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn total_pages_match_java_arithmetic() {
        assert_eq!(PaginationMeta::of(1, 20, 100).total_pages, 5);
        assert_eq!(PaginationMeta::of(1, 20, 101).total_pages, 6);
        assert_eq!(PaginationMeta::of(1, 20, 0).total_pages, 0);
        assert_eq!(PaginationMeta::of(1, 0, 3).total_pages, i32::MAX);
        assert_eq!(PaginationMeta::of(1, 0, 0).total_pages, 0);
        assert_eq!(PaginationMeta::of(1, -1, 3).total_pages, -3);
    }

    #[test]
    fn serializes_like_java() {
        let paged = PagedResponse::of(vec![1, 2], 1, 20, 2);
        assert_eq!(
            serde_json::to_string(&paged).unwrap(),
            r#"{"data":[1,2],"pagination":{"page":1,"size":20,"totalElements":2,"totalPages":1}}"#
        );
        assert_eq!(serde_json::to_string(&ApiResponse::of("x")).unwrap(), r#"{"data":"x"}"#);
    }
}
