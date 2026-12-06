//! Pages of lists that grow with the media (findings now; files and history
//! later): `?page=2&pageSize=50` in, `{ results, total, page, pageSize }` out.

use serde::{Deserialize, Serialize};

/// The most results a page can hold.
pub const MAX_PAGE_SIZE: u32 = 200;

const DEFAULT_PAGE_SIZE: u32 = 50;

/// Which page to show, from the query string. Both are optional.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PageRequest {
    /// From 1.
    #[serde(default = "first_page")]
    pub page: u32,
    #[serde(default = "default_page_size")]
    pub page_size: u32,
}

impl Default for PageRequest {
    fn default() -> Self {
        Self {
            page: first_page(),
            page_size: default_page_size(),
        }
    }
}

/// A [`PageRequest`] with a value out of range. The web app never sends one.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PageRequestError {
    #[error("page starts at 1")]
    Page,

    #[error("pageSize must be from 1 to {MAX_PAGE_SIZE}")]
    PageSize,
}

impl PageRequest {
    pub fn check(self) -> Result<Self, PageRequestError> {
        if self.page == 0 {
            return Err(PageRequestError::Page);
        }
        if self.page_size == 0 || self.page_size > MAX_PAGE_SIZE {
            return Err(PageRequestError::PageSize);
        }

        Ok(self)
    }

    /// For SQL's `LIMIT`.
    pub fn limit(self) -> i64 {
        i64::from(self.page_size)
    }

    /// For SQL's `OFFSET`.
    pub fn offset(self) -> i64 {
        i64::from(self.page.saturating_sub(1)) * i64::from(self.page_size)
    }
}

/// One page of a list. A page past the end is empty; `total` still counts
/// the whole list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Page<T> {
    pub results: Vec<T>,
    pub total: u64,
    pub page: u32,
    pub page_size: u32,
}

impl<T> Page<T> {
    pub fn new(request: PageRequest, results: Vec<T>, total: u64) -> Self {
        Self {
            results,
            total,
            page: request.page,
            page_size: request.page_size,
        }
    }
}

fn first_page() -> u32 {
    1
}

fn default_page_size() -> u32 {
    DEFAULT_PAGE_SIZE
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(page: u32, page_size: u32) -> PageRequest {
        PageRequest { page, page_size }
    }

    #[test]
    fn test_pages_count_from_one() {
        assert_eq!(request(1, 50).offset(), 0);
        assert_eq!(request(3, 50).offset(), 100);
        assert_eq!(request(3, 50).limit(), 50);
        assert_eq!(PageRequest::default(), request(1, 50));
    }

    #[test]
    fn test_out_of_range_requests_are_refused() {
        assert_eq!(request(0, 50).check(), Err(PageRequestError::Page));
        assert_eq!(request(1, 0).check(), Err(PageRequestError::PageSize));
        assert_eq!(
            request(1, MAX_PAGE_SIZE + 1).check(),
            Err(PageRequestError::PageSize)
        );
        assert_eq!(
            request(9, MAX_PAGE_SIZE).check(),
            Ok(request(9, MAX_PAGE_SIZE))
        );
    }

    #[test]
    fn test_the_query_string_may_leave_both_out() {
        let parsed: PageRequest = serde_json::from_str("{}").unwrap();
        assert_eq!(parsed, PageRequest::default());

        let parsed: PageRequest = serde_json::from_str(r#"{ "page": 2 }"#).unwrap();
        assert_eq!(parsed, request(2, 50));
    }
}
