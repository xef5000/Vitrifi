'use strict';
const byId = id => document.getElementById(id);
const snapshot = JSON.parse(byId('data').textContent);
const search = byId('search');
const category = byId('category');
const sections = {
  diagnostics: 'Diagnostics', unknowns: 'Unknowns', risks: 'Risks',
  features: 'Features', edges: 'Relationships', ownership: 'File ownership',
  assurance: 'Assurance', claims: 'Claims', evidence: 'Evidence', decisions: 'Decisions',
  generated: 'Generated views', limitations: 'Limitations'
};

function element(tag, text) {
  const node = document.createElement(tag);
  if (text !== undefined) node.textContent = text;
  return node;
}

function fields(value) {
  if (Array.isArray(value)) {
    if (!value.length) return 'None listed';
    const list = element('ul');
    for (const item of value) {
      const li = element('li');
      li.append(fields(item));
      list.append(li);
    }
    return list;
  }
  if (value && typeof value === 'object') {
    const list = element('dl');
    for (const [key, item] of Object.entries(value)) {
      const dd = element('dd');
      dd.append(fields(item));
      list.append(element('dt', key.replaceAll('_', ' ')), dd);
    }
    return list;
  }
  return String(value ?? 'Not recorded');
}

function record(key, row) {
  if (typeof row === 'string') return element('p', row);
  const details = element('details');
  const titles = {
    features: [row.name, row.kind, row.purpose],
    edges: [row.from, row.relation, row.to],
    ownership: [row.path, row.feature],
    assurance: [row.feature, `Static: ${row.static_status}`, `Runtime: ${row.runtime_status}`],
    claims: [row.id, row.status, row.text],
    evidence: [row.kind, row.status, row.feature],
    decisions: [row.id, row.title]
  };
  const title = titles[key] || [row.code, row.message];
  const summary = element('summary', title.filter(Boolean).join(' · ') || sections[key]);
  const location = row.location;
  const source = typeof location === 'string' ? location :
    [location?.path ?? location?.file ?? row.path, location?.line, location?.column].filter(Boolean).join(':');
  if (source && key !== 'ownership') summary.append(element('small', source));
  details.append(summary);
  details.addEventListener('toggle', () => {
    if (!details.open || details.childElementCount > 1) return;
    details.append(fields(row));
    // Follow a feature across contracts, edges, ownership and evidence.
    const names = key === 'edges' ? [row.from, row.to] : [row.feature ?? row.name];
    for (const name of new Set(names)) {
      if (typeof name !== 'string' || !name) continue;
      const button = element('button', `Find ${name}`);
      button.addEventListener('click', () => filterBy(name));
      details.append(button);
    }
  });
  return details;
}

const groups = Object.entries(sections).map(([key, title]) => {
  const rows = (snapshot[key] || []).map(row => ({row, text: JSON.stringify(row).toLowerCase()}));
  category.add(new Option(`${title} (${rows.length})`, key));
  return {key, title, rows};
});

function render() {
  const results = byId('results');
  results.replaceChildren();
  const query = search.value.trim().toLowerCase();
  let count = 0;
  for (const {key, title, rows} of groups) {
    if (category.value && category.value !== key) continue;
    const matches = query ? rows.filter(item => item.text.includes(query)) : rows;
    if (!matches.length) continue;
    count += matches.length;
    results.append(element('h2', `${title} (${matches.length})`));
    const list = element('div');
    results.append(list);
    const more = element('button', `Show more ${title.toLowerCase()}`);
    let offset = 0;
    function page() {
      const start = offset;
      for (const {row} of matches.slice(start, start + 50)) {
        list.append(record(key, row));
        offset++;
      }
      if (offset === matches.length) more.remove();
      if (start) list.children[start].querySelector('summary')?.focus();
    }
    more.addEventListener('click', page);
    results.append(more);
    page();
  }
  byId('count').textContent = count ? `${count} matching records` : 'No records found. Try another section or reset your search.';
}

function filterBy(text) {
  search.value = text;
  category.value = '';
  render();
  search.focus();
}

byId('overview').textContent = `Status: ${snapshot.status} · ${snapshot.features.length} features · ${snapshot.edges.length} relationships · ${snapshot.unknowns.length} unknowns`;
search.addEventListener('input', render);
category.addEventListener('change', render);
byId('reset').addEventListener('click', () => filterBy(''));
render();
byId('explorer').hidden = false;
