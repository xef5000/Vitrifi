byId('mode').textContent = 'LIVE WORKSPACE';
async function refresh() {
  const notice = byId('freshness');
  try {
    const response = await fetch('/snapshot.json', {cache: 'no-store', signal: AbortSignal.timeout(30000)});
    if (!response.ok) throw new Error('Snapshot unavailable');
    const text = await response.text();
    if (text !== byId('data').textContent) {
      update(JSON.parse(text));
      byId('data').textContent = text;
    }
    notice.textContent = '';
  } catch {
    notice.textContent = 'Refresh failed · showing the last snapshot. Retrying automatically.';
  } finally {
    setTimeout(refresh, 3000);
  }
}
setTimeout(refresh, 3000);
