//! 全文内容搜索策略、flate2 压缩富文档缓存、纯内存多格式提取器与进程外 COM IFilter 隔离运行器。

pub mod extractors;
pub mod ifilter_runner;
pub mod pdf_extractor;
pub mod policy;
pub mod rtf_extractor;
pub mod text_cache;
pub mod zip_xml_extractor;
