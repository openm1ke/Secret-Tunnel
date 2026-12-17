// HTTP availability precedes WebView2/WKWebView initialization on a cold start.
export async function waitForWebview({base, isRunning, timeout = 25000, interval = 100,
  fetchStatus = () => fetch(`${base}/status`, {signal:AbortSignal.timeout(1000)})}) {
  const start = performance.now();
  const end = start + timeout;
  let attempts = 0, last = 'not polled';
  while (performance.now() < end) {
    if (!isRunning()) throw new Error('QA application exited before webview readiness');
    attempts++;
    try {
      const response = await fetchStatus();
      const body = await response.json();
      last = {http:response.status, ready:body.value?.ready ?? null};
      if (response.ok && body.value?.ready === true) {
        return {attempts, ms:Math.round(performance.now()-start), ...last};
      }
    } catch (error) { last = String(error); }
    await new Promise(resolve => setTimeout(resolve, Math.min(interval, Math.max(0,end-performance.now()))));
  }
  throw new Error(`Webview readiness deadline exceeded: ${JSON.stringify(last)}`);
}
