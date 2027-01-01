use super::*;
use std::sync::atomic::AtomicBool;
use t3k_ipc::SearchPipeTransport;

#[test]
fn everything_ipc_handler_reads_refreshed_pipe_client_slot_after_demand_start() {
    struct StaleOfflineTransport {
        slot: Arc<Mutex<Arc<SearchPipeClient>>>,
        refreshed_pipe: Arc<SearchPipeClient>,
    }
    impl SearchPipeTransport for StaleOfflineTransport {
        fn is_pipe_available(&self, _pipe_name: &str, _wait_ms: u32) -> bool {
            false
        }
        fn exchange_frame(&self, _pipe_name: &str, _req: &[u8]) -> Result<Vec<u8>, String> {
            Err("stale client should not be queried after slot refresh".to_string())
        }
        fn trigger_on_demand_start(&self) -> bool {
            *self.slot.lock().unwrap_or_else(|e| e.into_inner()) =
                Arc::clone(&self.refreshed_pipe);
            true
        }
    }

    struct RefreshedOnlineTransport {
        ready: AtomicBool,
    }
    impl SearchPipeTransport for RefreshedOnlineTransport {
        fn is_pipe_available(&self, pipe_name: &str, _wait_ms: u32) -> bool {
            self.ready.load(Ordering::Acquire)
                && pipe_name.contains("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb")
        }
        fn exchange_frame(&self, _pipe_name: &str, _req: &[u8]) -> Result<Vec<u8>, String> {
            Ok(serde_json::to_vec(&json!({
                "status": "ready",
                "results": [{
                    "name": "report.txt",
                    "path": r"C:\docs\report.txt",
                    "isDirectory": false,
                    "size": 128
                }]
            }))
            .unwrap())
        }
        fn trigger_on_demand_start(&self) -> bool {
            false
        }
    }

    let refreshed_pipe = Arc::new(SearchPipeClient::new(
        "S-1-5-21-999",
        "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        true,
        Arc::new(RefreshedOnlineTransport {
            ready: AtomicBool::new(true),
        }),
    ));
    let slot: Arc<Mutex<Arc<SearchPipeClient>>> = Arc::new(Mutex::new(Arc::new(
        SearchPipeClient::new(
            "S-1-5-21-999",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            true,
            Arc::new({
                struct Empty;
                impl SearchPipeTransport for Empty {
                    fn is_pipe_available(&self, _: &str, _: u32) -> bool {
                        false
                    }
                    fn exchange_frame(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, String> {
                        Err("init".into())
                    }
                    fn trigger_on_demand_start(&self) -> bool {
                        false
                    }
                }
                Empty
            }),
        ),
    )));
    let stale_pipe = Arc::new(SearchPipeClient::new(
        "S-1-5-21-999",
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        true,
        Arc::new(StaleOfflineTransport {
            slot: Arc::clone(&slot),
            refreshed_pipe: Arc::clone(&refreshed_pipe),
        }),
    ));
    *slot.lock().unwrap() = stale_pipe;

    let pending = Arc::new(Mutex::new(PendingServiceSync::default()));
    let qid = Arc::new(AtomicU64::new(1));
    let handler = build_ipc_query_handler(Arc::clone(&slot), Arc::clone(&pending), qid);

    let reply = handler(&EverythingIpcQuery {
        is_version2: true,
        is_unicode: true,
        reply_hwnd_raw: 0,
        reply_copy_data_message: 0,
        search_flags: 0,
        search_string: "report.txt".to_string(),
        offset: 0,
        max_results: 10,
        sort_type: 0,
        request_flags: 0,
    });
    assert_eq!(reply.total_items, 1);
    assert_eq!(reply.items.len(), 1);
    assert_eq!(reply.items[0].full_path, r"C:\docs\report.txt");
}
