/**
 * scheduler.mjs — 资源感知多池并发执行调度器 (Resource-Aware Concurrent Test Scheduler)
 *
 * 工程防竞态铁律:
 *   1. cpu-parallel 池：多核高并发（受物理核数上限约束），支持 Rust / 前端 / 静态门禁 / 纯内存 C++ 单测并行；
 *   2. ocr-heavy 池：单槽独占（避免多个 ONNX Runtime 线程池争抢物理核导致空载超时抖动）；
 *   3. desktop-exclusive 池：严格串行（所有触碰 Windows 全局剪贴板 OpenClipboard、顶层 Win32 窗口类
 *      FindWindowW 或前台焦点的单测与 E2E 永不跨进程互相覆盖或互杀）；
 *   4. 三大资源池之间彼此安全并行（例如 ocr-heavy 与 desktop-exclusive 与 cpu-parallel 同跑），
 *      在零竞态前提下压缩总墙钟时间至理论下界。
 */

import os from 'node:os';
import { RESOURCE_POOL } from './constants.mjs';

class PoolSemaphore {
  constructor(limit) {
    this.limit = Math.max(1, limit);
    this.active = 0;
    this.queue = [];
  }

  async acquire() {
    if (this.active < this.limit) {
      this.active++;
      return;
    }
    await new Promise((resolve) => this.queue.push(resolve));
    this.active++;
  }

  release() {
    this.active = Math.max(0, this.active - 1);
    const next = this.queue.shift();
    if (next) next();
  }
}

/**
 * 按资源池约束并发调度一组任务
 *
 * 抗饥饿鲁棒性设计:
 *   - 默认启用 isolateDesktopPhase=true：先高并发跑完所有纯 CPU 任务 (cpu-parallel)，
 *     再在零 CPU 满载争抢的纯净环境下串行执行 desktop-exclusive（D3D11/SwapChain/剪贴板/1000Hz 实时计时/E2E），
 *     彻底根除多核满载引发的 VBlank/SPSC/剪贴板假阳性抖动；
 *   - 当调用方显式传入 isolateDesktopPhase=false 时，允许 cpu-parallel 与 desktop-exclusive 并行。
 *
 * @param {Array} items
 * @param {(item: any) => Promise<any>} runner
 * @param {{ cpuConcurrency?: number, failFast?: boolean, isolateDesktopPhase?: boolean }} options
 */
export async function scheduleWithResourcePools(
  items,
  runner,
  {
    cpuConcurrency = Math.max(2, Math.min(Math.floor(os.cpus().length / 2) || 2, 4)),
    failFast = false,
    isolateDesktopPhase = true,
  } = {}
) {
  const pools = new Map([
    [RESOURCE_POOL.CPU_PARALLEL, new PoolSemaphore(cpuConcurrency)],
    [RESOURCE_POOL.OCR_HEAVY, new PoolSemaphore(1)],
    [RESOURCE_POOL.DESKTOP_EXCLUSIVE, new PoolSemaphore(1)],
  ]);

  let aborted = false;
  const results = new Array(items.length);

  const runBatch = async (indexedItems) => {
    const tasks = indexedItems.map(async ({ item, index }) => {
      const poolName = item.resourcePool || RESOURCE_POOL.CPU_PARALLEL;
      const sem = pools.get(poolName) || pools.get(RESOURCE_POOL.CPU_PARALLEL);

      await sem.acquire();
      try {
        if (aborted) {
          results[index] = { item, status: 'aborted', passed: false, durationMs: 0 };
          return;
        }
        const res = await runner(item);
        results[index] = res;
        if (failFast && res && res.passed === false) {
          aborted = true;
        }
      } catch (err) {
        results[index] = {
          item,
          status: 'error',
          passed: false,
          durationMs: 0,
          error: err instanceof Error ? err.message : String(err),
        };
        if (failFast) aborted = true;
      } finally {
        sem.release();
      }
    });
    await Promise.all(tasks);
  };

  const indexed = items.map((item, index) => ({ item, index }));
  if (!isolateDesktopPhase) {
    await runBatch(indexed);
    return results;
  }

  // Phase 1: 纯 CPU 任务高并发完跑 (Rust / UI / Gates / 无桌面依赖 C++ 单测)
  const nonDesktop = indexed.filter((x) => (x.item.resourcePool || RESOURCE_POOL.CPU_PARALLEL) !== RESOURCE_POOL.DESKTOP_EXCLUSIVE);
  // Phase 2: 纯净无抢占环境依次执行 desktop-exclusive (剪贴板/D3D11/实时计时/E2E)
  const desktopOnly = indexed.filter((x) => (x.item.resourcePool || RESOURCE_POOL.CPU_PARALLEL) === RESOURCE_POOL.DESKTOP_EXCLUSIVE);

  if (nonDesktop.length > 0) {
    await runBatch(nonDesktop);
  }
  if (desktopOnly.length > 0 && !aborted) {
    await runBatch(desktopOnly);
  }
  return results;
}
