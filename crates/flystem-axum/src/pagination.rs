//! 通用分页查询参数与响应结构。

use serde::{Deserialize, Serialize};

fn default_page() -> u64 {
    1
}

fn default_page_size() -> u64 {
    20
}

/// 通用分页查询参数（`?page=1&page_size=20`）。
#[derive(Debug, Clone, Copy, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::IntoParams))]
pub struct PageQuery {
    #[serde(default = "default_page")]
    pub page: u64,
    #[serde(default = "default_page_size")]
    pub page_size: u64,
}

impl PageQuery {
    pub fn normalized_page(self) -> u64 {
        self.page.max(1)
    }

    pub fn limit(self) -> u64 {
        self.page_size.clamp(1, 200)
    }

    pub fn offset(self) -> u64 {
        (self.normalized_page() - 1) * self.limit()
    }
}

/// 通用分页响应体。
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PageResponse<T> {
    pub items: Vec<T>,
    pub total: u64,
    pub page: u64,
    pub page_size: u64,
}

impl<T> PageResponse<T> {
    pub fn new(items: Vec<T>, total: u64, query: PageQuery) -> Self {
        Self {
            items,
            total,
            page: query.normalized_page(),
            page_size: query.limit(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_query_clamps_bounds() {
        let q = PageQuery {
            page: 0,
            page_size: 999,
        };
        assert_eq!(q.normalized_page(), 1);
        assert_eq!(q.limit(), 200);
        assert_eq!(q.offset(), 0);

        let q2 = PageQuery {
            page: 3,
            page_size: 25,
        };
        assert_eq!(q2.offset(), 50);
    }
}
