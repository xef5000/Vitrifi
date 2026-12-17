'use strict';
const byId = id => document.getElementById(id);
const feature = byId('feature');
let snapshot, groups;
let node = '';
let edgeLimit = 12;
const search = byId('search');
const category = byId('category');
const sections = {
  ladder: 'Assurance ladder', gaps: 'Evidence gaps', changes: 'Changes & review hints',
  diagnostics: 'Diagnostics', unknowns: 'Unknowns', risks: 'Risks',
  features: 'Features', edges: 'Relationships', ownership: 'File ownership',
  assurance: 'Assurance', claims: 'Claims', evidence: 'Evidence', decisions: 'Decision rationale',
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
    decisions: [row.id, row.title, row.status, row.context],
    ladder: [row.id, row.level, row.status, row.provenance],
    gaps: [row.id || row.feature || row.kind, row.level, row.status || row.runtime_status, row.next],
    changes: [row.severity, row.change, row.declaration, ...(row.review_hints || []).slice(0, 4).map(hint => `${hint.field}: ${hint.change}`)]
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

function action(label, fn) {
  const button = element('button', label);
  button.addEventListener('click', fn);
  return button;
}

function lacksEvidence(row) {
  return row.kind !== 'decision' && (row.level === 'declared' || row.status !== 'passed' ||
    row.evidence.some(item => !item.fresh));
}

function update(data) {
  const selected = snapshot ? feature.value : data.focus || '';
  snapshot = data;
  const names = new Set(data.features.map(row => row.name));
  feature.replaceChildren(new Option('All features', ''));
  for (const name of names) feature.add(new Option(name, name));
  if (selected && !names.has(selected)) feature.add(new Option(`${selected} (absent)`, selected));
  feature.value = selected;
  byId('overview').textContent = `Workspace: ${data.status} · ${data.features.length} features · ${data.edges.length} relationships · ${data.unknowns.length} unknowns`;
  const gaps = [
    ...data.ladder.filter(lacksEvidence),
    ...data.assurance.filter(row => row.runtime_status !== 'passed'),
    ...data.evidence.filter(row => row.status !== 'passed')
  ];
  const records = {...data, gaps, changes: data.review?.changes || []};
  groups = Object.entries(sections).map(([key, title]) => {
    const rows = (records[key] || []).map(row => ({row, text: JSON.stringify(row).toLowerCase()}));
    return {key, title, rows};
  });
  scope();
}

function scope() {
  const name = feature.value;
  const paths = new Set(snapshot.features.filter(f => f.name === name).map(f => f.path));
  for (const row of snapshot.ownership) if (row.feature === name) paths.add(row.path);
  const endpoint = id => id === name || id.startsWith(`${name}::`) || paths.has(id);
  function belongs(key, row) {
    if (!name || key === 'limitations' || row.path === '.' || row.location?.path === '.') return true;
    if (key === 'features') return row.name === name;
    if (key === 'edges') return endpoint(row.from) || endpoint(row.to) || paths.has(row.location.path);
    if (key === 'generated') return paths.has(row);
    if (key === 'decisions') return row.feature === name || row.paths.some(path => paths.has(path)) || row.symbols.some(endpoint);
    if (key === 'changes') return paths.has(row.path) || [row.before, row.after].some(value =>
      value?.feature === name || value?.paths?.some(path => paths.has(path)));
    if (key === 'evidence' || (key === 'gaps' && !row.feature)) return true;
    return row.feature === name || paths.has(row.location?.path || row.path);
  }
  const section = category.value;
  category.replaceChildren(new Option('All sections', ''));
  const scoped = {};
  for (const group of groups) {
    group.visible = group.rows.filter(({row}) => belongs(group.key, row));
    scoped[group.key] = group.visible.map(item => item.row);
    category.add(new Option(`${group.title} (${group.visible.length})`, group.key));
  }
  category.value = section;
  dashboard(scoped);
  graph(scoped.edges);
  render();
}

function show(section, name = feature.value) {
  search.value = '';
  category.value = section;
  feature.value = name;
  node = '';
  edgeLimit = 12;
  scope();
  byId('results').scrollIntoView();
  byId('results').querySelector('summary')?.focus({preventScroll: true});
}

function dashboard(rows) {
  const cards = byId('cards');
  cards.replaceChildren();
  const summaries = new Map(rows.assurance.map(row => [row.path, row]));
  const levels = new Map();
  for (const row of rows.ladder) {
    if (!levels.has(row.path)) levels.set(row.path, new Map());
    const counts = levels.get(row.path);
    counts.set(row.level, (counts.get(row.level) || 0) + 1);
  }
  const missing = new Map();
  for (const row of rows.ladder) {
    if (lacksEvidence(row)) missing.set(row.path, (missing.get(row.path) || 0) + 1);
  }
  for (const {name, path} of rows.features.slice(0, 12)) {
    const card = element('article');
    const summary = summaries.get(path);
    const counts = Array.from(levels.get(path) || [], ([level, count]) => `${level}: ${count}`);
    card.append(element('h3', name), element('small', path),
      element('p', `Static: ${summary?.static_status || 'unknown'} · Runtime: ${summary?.runtime_status || 'unknown'}`),
      element('p', counts.join(' · ') || 'No ladder entries'));
    const gaps = element('p', `Ladder claims with evidence gaps: ${missing.get(path) || 0}`);
    if (missing.has(path)) gaps.className = 'gap';
    card.append(gaps, action('Ladder', () => show('ladder', name)), action('Evidence gaps', () => show('gaps', name)),
      action('Decision rationale', () => show('decisions', name)));
    cards.append(card);
  }
  if (!rows.features.length) cards.append('No matching feature.');
  if (rows.features.length > 12) cards.append('Showing 12 features. Choose any feature above to inspect it.');
  const review = byId('review');
  review.replaceChildren();
  if (snapshot.review) {
    const count = rows.changes.reduce((sum, row) => sum + row.review_hints.length, 0);
    review.append(`Merge base ${snapshot.review.base} · ${rows.changes.length} scoped changes · `,
      action(`${count} review hints`, () => show('changes')), ' Syntactic changes, not proof of runtime behavior.');
  } else review.append('Use --base REF to include changes and review hints.');
}

function graph(edges) {
  const links = byId('links');
  const matches = node ? edges.filter(edge => edge.from === node || edge.to === node) : edges;
  links.replaceChildren(`${matches.length} links `);
  function follow(id) {
    node = id;
    edgeLimit = 12;
    graph(edges);
    links.querySelector('button')?.focus();
  }
  if (node) links.append(action(`Clear node: ${node}`, () => follow('')));
  function endpoint(id) {
    const button = action(id, () => follow(id));
    button.setAttribute('aria-pressed', String(id === node));
    return button;
  }
  for (const edge of matches.slice(0, edgeLimit)) {
    const link = element('div');
    link.className = 'edge';
    const detail = record('edges', edge);
    detail.hidden = true;
    const arrow = action(`${edge.relation} →`, () => {
      detail.hidden = !detail.hidden;
      detail.open = !detail.hidden;
      arrow.setAttribute('aria-expanded', String(detail.open));
    });
    link.append(endpoint(edge.from), arrow, endpoint(edge.to));
    links.append(link, detail);
  }
  if (matches.length > edgeLimit) links.append(action('More links', () => { edgeLimit += 12; graph(edges); }));
}

function render() {
  const results = byId('results');
  results.replaceChildren();
  const query = search.value.trim().toLowerCase();
  let count = 0;
  for (const {key, title, visible: rows} of groups) {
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
  feature.value = '';
  node = '';
  edgeLimit = 12;
  scope();
  search.focus();
}

feature.addEventListener('change', () => { node = ''; edgeLimit = 12; scope(); });
search.addEventListener('input', render);
category.addEventListener('change', render);
byId('reset').addEventListener('click', () => filterBy(''));
update(JSON.parse(byId('data').textContent));
byId('explorer').hidden = false;
