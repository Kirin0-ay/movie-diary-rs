(() => {
  'use strict';

  // ------------------------------------------------------------------ 常量定义
  const TYPE_LABELS = {
    book: '图书', movie: '电影', tv: '剧集', anime: '动画',
    manga: '漫画', lightnovel: '轻小说', game: '游戏',
  };

  const TYPE_ORDER = ['movie', 'tv', 'anime', 'manga', 'lightnovel', 'book', 'game'];

  const STATUS_LABELS = {
    wish: { movie: '想看', tv: '想看', anime: '想看', book: '想读', manga: '想读', lightnovel: '想读', game: '想玩' },
    doing: { movie: '在看', tv: '在看', anime: '在看', book: '在读', manga: '在读', lightnovel: '在读', game: '在玩' },
    done: { movie: '看过', tv: '看过', anime: '看过', book: '读过', manga: '读过', lightnovel: '读过', game: '玩过' },
    dropped: { movie: '弃了', tv: '弃了', anime: '弃了', book: '弃了', manga: '弃了', lightnovel: '弃了', game: '弃了' },
  };

  const SOURCE_LABELS = {
    manual: '手动记录', douban: '豆瓣', bangumi: 'Bangumi', import: '导入',
    goodreads: 'Goodreads', letterboxd: 'Letterboxd', neodb: 'NeoDB', demo: '示例',
  };

  const PALETTES = [
    ['#544038', '#9c7866'], ['#2f544f', '#6b9a90'], ['#3f4c6b', '#778bb3'],
    ['#6e4347', '#b57b80'], ['#4e593a', '#8ea16e'], ['#385266', '#729ab5'],
    ['#5f4866', '#9f82a8'], ['#5b5244', '#9e927f'],
  ];

  const ICON = {
    star: '<svg class="star-ico" viewBox="0 0 24 24" aria-hidden="true"><use href="#i-star"></use></svg>',
    heartFill: '<svg class="ico" viewBox="0 0 24 24" aria-hidden="true"><use href="#i-heart-fill"></use></svg>',
    heart: '<svg class="ico" viewBox="0 0 24 24" aria-hidden="true"><use href="#i-heart"></use></svg>',
    chevron: '<svg class="ico" viewBox="0 0 24 24" aria-hidden="true"><use href="#i-chevron-down"></use></svg>',
    folder: '<svg class="ico" viewBox="0 0 24 24" aria-hidden="true"><use href="#i-folder"></use></svg>',
    x: '<svg class="ico" viewBox="0 0 24 24" aria-hidden="true"><use href="#i-x"></use></svg>',
    external: '<svg class="ico" viewBox="0 0 24 24" aria-hidden="true"><use href="#i-external"></use></svg>',
    sparkle: '<svg class="ico" viewBox="0 0 24 24" aria-hidden="true"><use href="#i-sparkle"></use></svg>',
    trash: '<svg class="ico" viewBox="0 0 24 24" aria-hidden="true"><use href="#i-trash"></use></svg>',
  };

  // ------------------------------------------------------------------ 全局状态
  const state = {
    items: [],
    type: '',
    status: '',
    tag: '',
    favoriteOnly: false,
    q: '',
    sort: 'updated',
    view: 'grid',
    groupByGenre: false,
    collapsedGenres: new Set(),
    statsOpen: false,
    detailId: null,
    editing: null,
    externalRating: 0,
    rating: 0,
    searchType: 'movie',
    searchContext: 'new',
    importBytes: null,
    importFilename: '',
    importPreview: null,
    importing: false,
  };

  const els = (id) => document.getElementById(id);
  const qs = (sel, root = document) => root.querySelector(sel);
  const qsa = (sel, root = document) => Array.from(root.querySelectorAll(sel));

  // 图片加载渐显
  document.addEventListener('load', (event) => {
    const node = event.target;
    if (node && node.tagName === 'IMG') node.classList.add('cover-ready');
  }, true);

  // ------------------------------------------------------------------ 宿主桥接
  function nativeShell() {
    if (window.ipc && typeof window.ipc.postMessage === 'function') return window.ipc;
    return window.chrome?.webview && typeof window.chrome.webview.postMessage === 'function'
      ? window.chrome.webview
      : null;
  }

  function nativePost(message) {
    const shell = nativeShell();
    if (!shell) return false;
    try {
      shell.postMessage(message);
      return true;
    } catch (_) {
      return false;
    }
  }

  function hasPywebview() {
    return Boolean(window.pywebview && window.pywebview.api);
  }

  function isPywebview() {
    return hasPywebview() && typeof window.pywebview.api.get_items === 'function';
  }

  function hasBridge() {
    return Boolean(nativeShell()) || hasPywebview();
  }

  function isDesktop() {
    return Boolean(nativeShell()) || isPywebview();
  }

  function arrayBufferToBase64(buffer) {
    const bytes = new Uint8Array(buffer);
    let binary = '';
    const chunk = 0x8000;
    for (let i = 0; i < bytes.length; i += chunk) {
      binary += String.fromCharCode.apply(null, bytes.subarray(i, i + chunk));
    }
    return btoa(binary);
  }

  async function desktopApi(path, options = {}) {
    const url = new URL(path, 'http://local');
    const query = Object.fromEntries(url.searchParams.entries());
    const method = String(options.method || 'GET').toUpperCase();
    const bridge = window.pywebview.api;
    let result;

    if (url.pathname === '/api/items' && method === 'GET') {
      result = await bridge.get_items(query);
    } else if (url.pathname === '/api/items' && method === 'POST') {
      result = await bridge.create_item(JSON.parse(options.body || '{}'));
    } else if (url.pathname.startsWith('/api/items/') && method === 'PUT') {
      result = await bridge.update_item(url.pathname.split('/').pop(), JSON.parse(options.body || '{}'));
    } else if (url.pathname.startsWith('/api/items/') && method === 'DELETE') {
      result = await bridge.delete_item(url.pathname.split('/').pop());
    } else if (url.pathname === '/api/douban/search') {
      result = await bridge.search_douban(query.q || '', query.type || 'movie');
    } else if (url.pathname === '/api/douban/subject') {
      result = await bridge.get_subject(
        query.type || 'movie', query.id || '', query.media || '', query.url || '', query.source || 'auto',
      );
    } else if (url.pathname === '/api/genres' && method === 'GET') {
      result = await bridge.get_genres();
    } else if (url.pathname === '/api/genres' && method === 'POST') {
      result = await bridge.add_genre(JSON.parse(options.body || '{}'));
    } else if (url.pathname === '/api/genres' && method === 'PUT') {
      result = await bridge.rename_genre(JSON.parse(options.body || '{}'));
    } else if (url.pathname === '/api/genres' && method === 'DELETE') {
      result = await bridge.delete_genre(query.name || '');
    } else if (url.pathname === '/api/enrich') {
      result = await bridge.enrich(JSON.parse(options.body || '{}'));
    } else if (url.pathname === '/api/import') {
      const payload = {
        dry_run: query.dry_run === '1',
        type: query.type || 'auto',
        status: query.status || 'auto',
        mode: query.mode || 'skip',
        filename: query.filename || '',
      };
      if (typeof options.body === 'string') {
        const parsed = JSON.parse(options.body || '{}');
        payload.text = parsed.text || '';
        if (parsed.filename) payload.filename = parsed.filename;
      } else if (options.body && (options.body instanceof ArrayBuffer || ArrayBuffer.isView(options.body))) {
        payload.data = arrayBufferToBase64(
          options.body instanceof ArrayBuffer ? options.body : options.body.buffer,
        );
      } else {
        throw new Error('没有可导入的内容');
      }
      result = await bridge.import_data(payload);
    } else if (url.pathname === '/api/stats') {
      result = await bridge.get_stats();
    } else if (url.pathname === '/api/demo') {
      result = await bridge.demo();
    } else if (url.pathname === '/api/export') {
      result = await bridge.save_export(query.format || 'csv');
    } else if (url.pathname === '/api/cover') {
      result = await bridge.get_cover(query.url || '');
    } else {
      throw new Error(`未知接口：${url.pathname}`);
    }

    if (result && result.error) throw new Error(result.error);
    return result;
  }

  async function api(path, options = {}) {
    if (isPywebview()) return desktopApi(path, options);
    const response = await fetch(path, options);
    let data = null;
    try {
      data = await response.json();
    } catch (_) {
      throw new Error(`服务返回异常（${response.status}）`);
    }
    if (!response.ok) throw new Error(data?.error || `请求失败（${response.status}）`);
    return data;
  }

  function postJSON(path, payload) {
    return api(path, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload),
    });
  }

  function putJSON(path, payload) {
    return api(path, {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload),
    });
  }

  // ------------------------------------------------------------------ 工具函数
  function esc(value) {
    return String(value ?? '')
      .replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;')
      .replace(/"/g, '&quot;').replace(/'/g, '&#39;');
  }

  function isProxiedImage(url) {
    try {
      const host = new URL(url, location.href).hostname.toLowerCase();
      return host === 'douban.com' || host.endsWith('.douban.com')
        || host === 'doubanio.com' || host.endsWith('.doubanio.com')
        || host === 'bgm.tv' || host.endsWith('.bgm.tv')
        || host === 'bangumi.tv' || host.endsWith('.bangumi.tv');
    } catch (_) {
      return false;
    }
  }

  function imageSrc(url) {
    if (!url) return '';
    if (isPywebview()) return isProxiedImage(url) ? '' : url;
    if (isProxiedImage(url)) return `/api/cover?url=${encodeURIComponent(url)}`;
    return url;
  }

  const coverCache = new Map();
  let coverObserver = null;

  async function loadCoverInto(img, url) {
    if (!img || !url || !isPywebview()) return;
    const token = `${Date.now()}-${Math.random()}`;
    img.dataset.coverToken = token;
    try {
      let source = coverCache.get(url);
      if (!source) {
        const result = await window.pywebview.api.get_cover(url);
        if (result?.data) {
          source = result.data;
          coverCache.set(url, source);
        }
      }
      if (source && img.dataset.coverToken === token) {
        img.src = source;
        img.hidden = false;
      }
    } catch (_) {}
  }

  function hydrateCovers(root = document) {
    if (!isPywebview()) return;
    qsa('img[data-cover]', root).forEach((img) => {
      if (img.dataset.coverQueued) return;
      img.dataset.coverQueued = '1';
      if (!('IntersectionObserver' in window)) {
        loadCoverInto(img, img.dataset.cover);
        return;
      }
      if (!coverObserver) {
        coverObserver = new IntersectionObserver((entries, observer) => {
          entries.forEach((entry) => {
            if (!entry.isIntersecting) return;
            observer.unobserve(entry.target);
            loadCoverInto(entry.target, entry.target.dataset.cover);
          });
        }, { rootMargin: '300px' });
      }
      coverObserver.observe(img);
    });
  }

  function typeLabel(type) { return TYPE_LABELS[type] || '其他'; }
  function statusLabel(status, type = '') {
    const map = STATUS_LABELS[status] || STATUS_LABELS.done;
    return type && map[type] ? map[type] : (status === 'wish' ? '想看' : status === 'doing' ? '在看' : status === 'dropped' ? '弃了' : '看过');
  }
  function externalSourceLabel(item) {
    return item.source === 'bangumi' ? 'Bangumi' : '豆瓣';
  }

  function starsHTML(rating) {
    if (!rating) return '<span class="unrated">未评分</span>';
    let out = `<span class="stars" title="${rating} 星" aria-label="${rating} 星">`;
    for (let i = 1; i <= 5; i += 1) {
      const fill = Math.max(0, Math.min(1, rating - (i - 1))) * 100;
      out += `<span class="star"><span class="fill" style="width:${fill}%">${ICON.star}</span>${ICON.star}</span>`;
    }
    return `${out}</span>`;
  }

  function posterVars(title) {
    let hash = 0;
    for (const ch of String(title || '')) hash = (hash * 31 + ch.codePointAt(0)) >>> 0;
    const [c1, c2] = PALETTES[hash % PALETTES.length];
    return `--c1:${c1};--c2:${c2}`;
  }

  function coverInner(item) {
    const initial = (item.title || '影').trim().slice(0, 1);
    const fallback = `<div class="poster-fallback"><span>${esc(initial)}</span><small>${esc(typeLabel(item.type))}</small></div>`;
    if (!item.cover) return fallback;
    if (isPywebview() && isProxiedImage(item.cover)) {
      return `${fallback}<img data-cover="${esc(item.cover)}" alt="" referrerpolicy="no-referrer">`;
    }
    return `${fallback}<img src="${esc(imageSrc(item.cover))}" alt="" loading="lazy" referrerpolicy="no-referrer" onerror="this.remove()">`;
  }

  function genreList(item) {
    return String(item.genres || '')
      .split(/[/,，、;；|]/)
      .map((name) => name.trim())
      .filter(Boolean);
  }

  function formatDisplayDate(value) {
    const text = String(value || '').trim();
    if (!text) return '';
    return text.replace('T', ' ').slice(0, 16);
  }

  function pad2(v) { return String(v).padStart(2, '0'); }

  function nowDateTimeLocal() {
    const d = new Date();
    return `${d.getFullYear()}-${pad2(d.getMonth() + 1)}-${pad2(d.getDate())}T${pad2(d.getHours())}:${pad2(d.getMinutes())}`;
  }

  function toDateTimeLocal(value, fallback = '') {
    const text = String(value || '').trim();
    if (!text) return fallback ? toDateTimeLocal(fallback) : '';
    const m = text.match(/^(\d{4})-(\d{2})-(\d{2})(?:[T ](\d{2}):(\d{2}))?/);
    if (!m) return fallback || text.slice(0, 16);
    const base = `${m[1]}-${m[2]}-${m[3]}`;
    if (m[4]) return `${base}T${m[4]}:${m[5]}`;
    const created = String(fallback || '').match(/^(\d{4}-\d{2}-\d{2})T(\d{2}:\d{2})/);
    if (created && created[1] === base) return `${base}T${created[2]}`;
    return `${base}T00:00`;
  }

  function toast(message, options = {}) {
    const node = els('toast');
    node.textContent = message;
    node.classList.toggle('error', Boolean(options.error));
    node.classList.add('show');
    clearTimeout(toast.timer);
    if (!options.sticky) {
      toast.timer = setTimeout(() => node.classList.remove('show'), options.duration || 2600);
    }
    return node;
  }

  // ------------------------------------------------------------------ 数据加载与筛选
  async function load() {
    try {
      const data = await api('/api/items');
      state.items = data.items || [];
      render();
      if (state.detailId !== null) {
        const current = state.items.find((it) => it.id === state.detailId);
        if (current) renderDetail(current);
        else closeDetail();
      }
    } catch (error) {
      console.error(error);
      toast(error.message, { error: true, duration: 5000 });
    }
  }

  function hasActiveFilters() {
    return Boolean(state.type || state.status || state.tag || state.favoriteOnly || state.q.trim());
  }

  function clearAllFilters() {
    state.type = '';
    state.status = '';
    state.tag = '';
    state.favoriteOnly = false;
    state.q = '';
    els('searchInput').value = '';
    els('btnClearSearch').hidden = true;
    render();
  }

  function visibleItems() {
    let items = state.items.slice();
    if (state.type) items = items.filter((item) => item.type === state.type);
    if (state.status) items = items.filter((item) => item.status === state.status);
    if (state.favoriteOnly) items = items.filter((item) => Boolean(item.favorite));
    if (state.tag) items = items.filter((item) => (item.tag_list || []).includes(state.tag));

    const query = state.q.trim().toLowerCase();
    if (query) {
      items = items.filter((item) => [
        item.title, item.original_title, item.creator, item.extra,
        item.tags, item.genres, item.review, item.summary, item.quote, String(item.year || ''),
      ].join(' ').toLowerCase().includes(query));
    }

    const sorters = {
      updated: (a, b) => String(b.updated_at).localeCompare(String(a.updated_at)),
      rating: (a, b) => (b.rating || -1) - (a.rating || -1) || String(b.updated_at).localeCompare(String(a.updated_at)),
      year: (a, b) => (b.year || 0) - (a.year || 0),
      watched: (a, b) => String(b.watched_at || '').localeCompare(String(a.watched_at || '')),
      title: (a, b) => String(a.title).localeCompare(String(b.title), 'zh-Hans-CN'),
    };
    items.sort(sorters[state.sort] || sorters.updated);
    return items;
  }

  // ------------------------------------------------------------------ 视图渲染
  function render() {
    renderSidebar();
    const items = visibleItems();
    renderHeading(items);
    renderActiveFilters();

    if (state.statsOpen) {
      els('gridView').hidden = true;
      els('genreView').hidden = true;
      els('statsView').hidden = false;
      renderStats();
    } else if (state.groupByGenre) {
      els('gridView').hidden = true;
      els('statsView').hidden = true;
      els('genreView').hidden = false;
      renderGenreGroups(items);
    } else {
      els('statsView').hidden = true;
      els('genreView').hidden = true;
      els('gridView').hidden = false;
      renderGrid(items);
    }
  }

  function renderSidebar() {
    els('countAll').textContent = state.items.length;
    els('countBook').textContent = state.items.filter((i) => i.type === 'book').length;
    els('countMovie').textContent = state.items.filter((i) => i.type === 'movie').length;
    els('countTv').textContent = state.items.filter((i) => i.type === 'tv').length;
    els('countAnime').textContent = state.items.filter((i) => i.type === 'anime').length;
    els('countManga').textContent = state.items.filter((i) => i.type === 'manga').length;
    els('countLightnovel').textContent = state.items.filter((i) => i.type === 'lightnovel').length;
    els('countGame').textContent = state.items.filter((i) => i.type === 'game').length;
    els('countFav').textContent = state.items.filter((i) => i.favorite).length;

    qsa('#typeNav .nav-item').forEach((btn) => {
      const active = !state.statsOpen && !state.favoriteOnly && btn.dataset.type === state.type;
      btn.classList.toggle('active', active);
    });

    els('btnFavFilter').classList.toggle('active', !state.statsOpen && state.favoriteOnly);
    els('btnGenres').classList.toggle('active', !state.statsOpen && state.groupByGenre);
    els('btnStats').classList.toggle('active', state.statsOpen);

    qsa('#groupToggle button').forEach((btn) => {
      btn.classList.toggle('active', (btn.dataset.group === 'genre') === state.groupByGenre);
    });

    // 状态胶囊文案随当前选中介质自适应
    const stContext = state.type || 'movie';
    qsa('#statusChips .pill').forEach((btn) => {
      btn.classList.toggle('active', btn.dataset.status === state.status);
      const labelNode = btn.querySelector('[data-st-label]');
      if (labelNode) {
        const key = labelNode.dataset.stLabel;
        labelNode.textContent = statusLabel(key, stContext);
      }
    });

    // 常用标签云
    const counts = new Map();
    state.items.forEach((item) => {
      (item.tag_list || []).forEach((tag) => counts.set(tag, (counts.get(tag) || 0) + 1));
    });
    const topTags = [...counts.entries()]
      .sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0], 'zh-Hans-CN'))
      .slice(0, 18);

    const cloud = els('tagCloud');
    if (!topTags.length) {
      cloud.innerHTML = '<span class="side-empty">记录标签后会自动出现在这里</span>';
    } else {
      cloud.innerHTML = topTags.map(([tag, count]) => (
        `<button type="button" data-tag="${esc(tag)}" class="${state.tag === tag ? 'active' : ''}" title="${count} 条">${esc(tag)}</button>`
      )).join('');
    }
  }

  function renderHeading(items) {
    let title = '全部收藏';
    if (state.statsOpen) title = '数据统计';
    else if (state.favoriteOnly) title = '特别喜欢';
    else if (state.tag) title = `# ${state.tag}`;
    else if (state.type) title = TYPE_LABELS[state.type];
    els('viewTitle').textContent = title;

    let sub = '';
    if (state.statsOpen) {
      sub = `基于本机 ${state.items.length} 条书影记录实时汇总`;
    } else if (hasActiveFilters()) {
      sub = `当前筛选匹配 ${items.length} 条（共 ${state.items.length} 条）`;
    } else {
      const screen = state.items.filter((i) => ['movie', 'tv', 'anime'].includes(i.type)).length;
      const reading = state.items.filter((i) => ['book', 'manga', 'lightnovel'].includes(i.type)).length;
      const games = state.items.filter((i) => i.type === 'game').length;
      sub = state.items.length
        ? `共 ${state.items.length} 条 · 影视 ${screen} · 阅读 ${reading} · 游戏 ${games}`
        : '还没有记录，记下第一部触动你的作品吧。';
    }
    els('viewSub').textContent = sub;
  }

  function renderActiveFilters() {
    const bar = els('activeFilters');
    if (state.statsOpen || !hasActiveFilters()) {
      bar.hidden = true;
      bar.innerHTML = '';
      return;
    }
    const chips = [];
    if (state.type) chips.push({ key: 'type', label: `类型：${typeLabel(state.type)}` });
    if (state.favoriteOnly) chips.push({ key: 'favoriteOnly', label: '仅看特别喜欢' });
    if (state.status) chips.push({ key: 'status', label: `状态：${statusLabel(state.status, state.type || 'movie')}` });
    if (state.tag) chips.push({ key: 'tag', label: `标签：#${state.tag}` });
    if (state.q.trim()) chips.push({ key: 'q', label: `搜索：“${state.q.trim()}”` });

    bar.hidden = false;
    bar.innerHTML = chips.map((chip) => (
      `<span class="filter-chip">${esc(chip.label)}<button type="button" data-clear="${chip.key}" aria-label="移除筛选">${ICON.x}</button></span>`
    )).join('') + '<button type="button" class="clear-all-btn" id="btnClearAllFilters">清空筛选</button>';
  }

  function cardHTML(item) {
    const meta = [typeLabel(item.type), item.year, item.creator].filter(Boolean).join(' · ');
    const excerpt = item.review || item.summary || '';
    const selected = state.detailId === item.id ? 'selected' : '';
    return `
      <button type="button" class="card ${selected}" data-id="${item.id}" aria-label="${esc(item.title)}">
        <div class="poster" style="${posterVars(item.title)}">
          ${coverInner(item)}
        </div>
        <div class="card-body">
          <h3 class="card-title">${esc(item.title)}</h3>
          <p class="card-meta">${esc(meta || typeLabel(item.type))}</p>
          <div class="card-foot">
            ${starsHTML(item.rating)}
            ${item.external_rating ? `<span class="ext-score" title="外部参考评分">${externalSourceLabel(item)} ${Number(item.external_rating).toFixed(1)}</span>` : ''}
          </div>
          ${excerpt ? `<p class="card-excerpt">${item.review ? '' : '<span class="excerpt-tag">简介</span>'}${esc(excerpt)}</p>` : ''}
        </div>
        <span class="status-badge ${esc(item.status)}">${esc(statusLabel(item.status, item.type))}</span>
        ${item.favorite ? `<span class="fav-mark" title="特别喜欢">${ICON.heartFill}</span>` : ''}
      </button>`;
  }

  function renderGrid(items) {
    const grid = els('grid');
    grid.className = `grid ${state.view === 'list' ? 'list' : ''}`;
    grid.innerHTML = items.map(cardHTML).join('');
    hydrateCovers(grid);

    const empty = els('empty');
    empty.hidden = items.length > 0;
    if (!items.length) {
      const filtered = hasActiveFilters();
      els('emptyTitle').textContent = filtered ? '没有找到符合条件的作品' : '书影档案还是空的';
      els('emptyDesc').textContent = filtered
        ? '试试更换关键词，或者点击上方「清空筛选」查看全部收藏。'
        : '可以从 Bangumi / 豆瓣在线搜索添加，也可以手动记下刚看完的作品，或先载入几条示例看看效果。';
      els('emptyDemo').hidden = state.items.length > 0;
    }
  }

  function renderGenreGroups(items) {
    const view = els('genreView');
    if (!items.length) {
      view.innerHTML = `
        <div class="empty">
          <div class="empty-badge">${ICON.folder}</div>
          <h3>还没有可归档的题材</h3>
          <p>在记录中填写「题材」后，作品会自动按第一题材归入对应的题材书架。</p>
          <div class="empty-actions">
            <button type="button" class="btn ghost" id="btnManageGenresEmpty">管理题材</button>
          </div>
        </div>`;
      return;
    }

    const groups = new Map();
    items.forEach((item) => {
      const primary = genreList(item)[0] || '未分类';
      if (!groups.has(primary)) groups.set(primary, []);
      groups.get(primary).push(item);
    });

    const ordered = [...groups.entries()].sort((a, b) => {
      if (a[0] === '未分类') return 1;
      if (b[0] === '未分类') return -1;
      return b[1].length - a[1].length || a[0].localeCompare(b[0], 'zh-Hans-CN');
    });

    const allCollapsed = ordered.every(([g]) => state.collapsedGenres.has(g));
    view.innerHTML = `
      <div class="genre-toolbar">
        <span>共 ${ordered.length} 个题材书架 · 按每条记录的第一题材自动归档</span>
        <div class="genre-toolbar-actions">
          <button type="button" class="btn subtle sm" id="btnToggleAllGenres">${allCollapsed ? '全部展开' : '全部折叠'}</button>
          <button type="button" class="btn ghost sm" id="btnManageGenres">管理题材</button>
        </div>
      </div>
      <div class="genre-groups">
        ${ordered.map(([genre, groupItems]) => {
          const collapsed = state.collapsedGenres.has(genre);
          return `
            <section class="genre-group ${collapsed ? 'collapsed' : ''}" data-genre="${esc(genre)}">
              <button type="button" class="genre-head" data-genre="${esc(genre)}" aria-expanded="${!collapsed}">
                <span class="genre-chevron">${ICON.chevron}</span>
                <span class="genre-folder">${ICON.folder}</span>
                <h3>${esc(genre)}</h3>
                <em>${groupItems.length}</em>
              </button>
              <div class="grid ${state.view === 'list' ? 'list' : ''}">${groupItems.map(cardHTML).join('')}</div>
            </section>`;
        }).join('')}
      </div>`;
    hydrateCovers(view);
  }

  function renderStats() {
    const items = state.items;
    const total = items.length;
    const done = items.filter((i) => i.status === 'done').length;
    const rated = items.filter((i) => i.rating > 0);
    const external = items.filter((i) => i.external_rating > 0);
    const sum = rated.reduce((acc, i) => acc + i.rating, 0);
    const extSum = external.reduce((acc, i) => acc + i.external_rating, 0);
    const chars = items.reduce((acc, i) => acc + (i.review || '').length, 0);
    const favs = items.filter((i) => i.favorite).length;

    const ratingSteps = [5, 4.5, 4, 3.5, 3, 2.5, 2, 1.5, 1, 0.5];
    const dist = Object.fromEntries(ratingSteps.map((v) => [v, 0]));
    rated.forEach((i) => {
      const key = Math.round(i.rating * 2) / 2;
      dist[key] = (dist[key] || 0) + 1;
    });
    const distMax = Math.max(1, ...Object.values(dist));

    const typeCounts = Object.fromEntries(TYPE_ORDER.map((t) => [t, 0]));
    items.forEach((i) => { typeCounts[i.type] = (typeCounts[i.type] || 0) + 1; });

    const colors = {
      movie: 'var(--chart-1)', tv: 'var(--chart-2)', anime: 'var(--chart-3)',
      manga: 'var(--chart-4)', lightnovel: 'var(--chart-5)', book: 'var(--chart-6)', game: 'var(--chart-7)',
    };
    let offset = 0;
    const stops = [];
    TYPE_ORDER.forEach((t) => {
      const pct = total ? (typeCounts[t] / total) * 100 : 0;
      if (pct > 0) stops.push(`${colors[t]} ${offset}% ${offset + pct}%`);
      offset += pct;
    });
    const donutStyle = stops.length ? `background: conic-gradient(${stops.join(',')});` : 'background: var(--surface-3);';

    const yearCounts = {};
    items.forEach((i) => {
      const y = (i.watched_at || '').slice(0, 4) || (i.year ? String(i.year) : '');
      if (y) yearCounts[y] = (yearCounts[y] || 0) + 1;
    });
    const years = Object.entries(yearCounts).sort((a, b) => a[0].localeCompare(b[0])).slice(-8);
    const yearMax = Math.max(1, ...years.map(([, c]) => c));

    const tagCounts = new Map();
    items.forEach((i) => (i.tag_list || []).forEach((t) => tagCounts.set(t, (tagCounts.get(t) || 0) + 1)));
    const topTags = [...tagCounts.entries()].sort((a, b) => b[1] - a[1]).slice(0, 16);

    els('statsView').innerHTML = `
      <div class="stat-grid">
        <div class="stat-card"><div class="stat-label">馆藏总计</div><div class="stat-value">${total}<small>部</small></div><div class="stat-note">已完成 ${done} 部</div></div>
        <div class="stat-card"><div class="stat-label">我的平均分</div><div class="stat-value">${rated.length ? (sum / rated.length).toFixed(1) : '—'}<small>/ 5</small></div><div class="stat-note">共 ${rated.length} 部打过星</div></div>
        <div class="stat-card"><div class="stat-label">外部平均分</div><div class="stat-value">${external.length ? (extSum / external.length).toFixed(1) : '—'}<small>/ 10</small></div><div class="stat-note">${external.length} 部含豆瓣 / Bangumi 分</div></div>
        <div class="stat-card"><div class="stat-label">观后感字数</div><div class="stat-value">${chars.toLocaleString('zh-CN')}<small>字</small></div><div class="stat-note">${favs} 部标记特别喜欢</div></div>
      </div>
      <div class="stat-panels">
        <div class="panel">
          <div class="panel-head"><h3>个人评分分布</h3><span>半星制</span></div>
          ${ratingSteps.map((val) => `
            <div class="bar-row">
              <span>${val.toFixed(1)} ★</span>
              <div class="bar-track"><div class="bar-fill" style="width:${(dist[val] / distMax) * 100}%"></div></div>
              <span class="bar-count">${dist[val]}</span>
            </div>`).join('')}
        </div>
        <div class="panel">
          <div class="panel-head"><h3>介质构成</h3><span>${total} 部作品</span></div>
          <div class="donut-wrap">
            <div class="donut" style="${donutStyle}"><div class="donut-center"><strong>${total}</strong><span>总计</span></div></div>
            <div class="legend">${TYPE_ORDER.map((t) => `<div><i style="background:${colors[t]}"></i>${TYPE_LABELS[t]}<b>${typeCounts[t]}</b></div>`).join('')}</div>
          </div>
        </div>
        <div class="panel">
          <div class="panel-head"><h3>年度足迹</h3><span>按观看 / 读完年份</span></div>
          <div class="year-chart">
            ${years.length ? years.map(([y, c]) => `
              <div class="year-col" title="${y} 年 · ${c} 部">
                <em>${c}</em>
                <div class="year-bar-area"><div class="year-bar" style="height:${Math.max(4, (c / yearMax) * 100)}%"></div></div>
                <b>${y.slice(2)}</b>
              </div>`).join('') : '<p class="hint">记录中还没有年份信息。</p>'}
          </div>
        </div>
        <div class="panel">
          <div class="panel-head"><h3>高频标签</h3><span>点击可直达筛选</span></div>
          <div class="tag-list">
            ${topTags.length ? topTags.map(([t, c]) => `<button type="button" data-stat-tag="${esc(t)}">#${esc(t)} · ${c}</button>`).join('') : '<p class="hint">还没有添加标签。</p>'}
          </div>
        </div>
      </div>`;
  }

  // ------------------------------------------------------------------ 右侧沉浸式详情抽屉
  function openDetail(item) {
    state.detailId = item.id;
    renderDetail(item);
    els('drawerBackdrop').hidden = false;
    els('detailDrawer').classList.add('open');
    els('detailDrawer').setAttribute('aria-hidden', 'false');
    qsa('.card').forEach((c) => c.classList.toggle('selected', Number(c.dataset.id) === item.id));
  }

  function closeDetail() {
    state.detailId = null;
    els('drawerBackdrop').hidden = true;
    els('detailDrawer').classList.remove('open');
    els('detailDrawer').setAttribute('aria-hidden', 'true');
    qsa('.card.selected').forEach((c) => c.classList.remove('selected'));
  }

  function renderDetail(item) {
    const badges = [
      `<span class="drawer-tag">${esc(typeLabel(item.type))}</span>`,
      `<span class="drawer-tag">${esc(SOURCE_LABELS[item.source] || item.source || '手动记录')}</span>`,
    ];
    if (item.external_rating) {
      badges.push(`<span class="drawer-tag">${externalSourceLabel(item)} ${Number(item.external_rating).toFixed(1)}</span>`);
    }
    els('drawerBadges').innerHTML = badges.join('');

    const favBtn = els('drawerFavBtn');
    favBtn.classList.toggle('fav-active', Boolean(item.favorite));
    favBtn.innerHTML = item.favorite ? ICON.heartFill : ICON.heart;

    const reading = ['book', 'manga', 'lightnovel'].includes(item.type);
    const playing = item.type === 'game';
    const creatorLabel = playing ? '开发商' : (reading ? '作者' : (item.type === 'anime' ? '制作' : '导演'));
    const extraLabel = playing ? '平台' : (reading ? '出版/译者' : (item.type === 'anime' ? '话数' : '主演'));
    const dateLabel = playing ? '游玩' : (reading ? '读完' : '观看');

    const facts = [];
    if (item.year || item.country) facts.push(`<span><b>发行</b>${esc([item.year, item.country].filter(Boolean).join(' · '))}</span>`);
    if (item.creator) facts.push(`<span><b>${creatorLabel}</b>${esc(item.creator)}</span>`);
    if (item.extra) facts.push(`<span><b>${extraLabel}</b>${esc(item.extra)}</span>`);
    if (item.watched_at) facts.push(`<span><b>${dateLabel}</b>${esc(formatDisplayDate(item.watched_at))}</span>`);

    const genres = genreList(item);
    const tags = item.tag_list || [];
    const statuses = ['wish', 'doing', 'done', 'dropped'];

    els('drawerBody').innerHTML = `
      <div class="drawer-hero">
        <div class="poster drawer-poster" style="${posterVars(item.title)}">${coverInner(item)}</div>
        <div>
          <h2 class="drawer-title">${esc(item.title)}</h2>
          ${item.original_title ? `<p class="drawer-original">${esc(item.original_title)}</p>` : ''}
          <div class="drawer-facts">${facts.join('') || '<span class="hint">暂无基础档案信息</span>'}</div>
        </div>
      </div>

      <div class="drawer-controls">
        <div class="quick-status" id="drawerStatusGroup">
          ${statuses.map((st) => `
            <button type="button" class="${item.status === st ? `active ${st}` : ''}" data-quick-status="${st}">
              ${esc(statusLabel(st, item.type))}
            </button>`).join('')}
        </div>
        <div class="drawer-control-row">
          <span class="drawer-control-label">我的评分</span>
          <div class="rating-input" id="drawerRating"></div>
        </div>
      </div>

      <div class="drawer-section">
        <div class="drawer-section-title">我的观后感</div>
        ${item.review
          ? `<div class="drawer-review">${esc(item.review)}</div>`
          : '<button type="button" class="drawer-review-empty" id="drawerWriteReview">还没有写观后感，点击记下此刻的想法…</button>'}
      </div>

      ${item.quote ? `
        <div class="drawer-section">
          <div class="drawer-section-title">金句摘录</div>
          <blockquote class="drawer-quote">${esc(item.quote)}</blockquote>
        </div>` : ''}

      ${(genres.length || tags.length) ? `
        <div class="drawer-section">
          <div class="drawer-section-title">题材与标签</div>
          <div class="drawer-chips">
            ${genres.map((g) => `<button type="button" class="drawer-chip" data-drawer-genre="${esc(g)}">${esc(g)}</button>`).join('')}
            ${tags.map((t) => `<button type="button" class="drawer-chip" data-drawer-tag="${esc(t)}">#${esc(t)}</button>`).join('')}
          </div>
        </div>` : ''}

      ${item.summary ? `
        <div class="drawer-section">
          <div class="drawer-section-title">剧情 / 内容简介</div>
          <div class="drawer-summary">${esc(item.summary)}</div>
        </div>` : ''}
    `;

    hydrateCovers(els('drawerBody'));
    mountRatingWidget(els('drawerRating'), item.rating || 0, async (newRating) => {
      await quickPatchItem(item.id, { rating: newRating }, newRating ? `已评 ${newRating} 星` : '已清除评分');
    });

    els('drawerFoot').innerHTML = `
      <div class="drawer-foot-left">
        ${item.link ? `<a class="btn ghost sm" href="${esc(item.link)}" target="_blank" rel="noopener">${ICON.external}<span>原条目</span></a>` : ''}
        ${(!item.cover || !item.summary) ? `<button type="button" class="btn ghost sm" id="drawerEnrichBtn">${ICON.sparkle}<span>补全信息</span></button>` : ''}
      </div>
      <button type="button" class="btn danger ghost sm" id="drawerDeleteBtn">${ICON.trash}<span>删除</span></button>
    `;
  }

  async function quickPatchItem(itemId, patch, successMsg) {
    try {
      const updated = await putJSON(`/api/items/${itemId}`, patch);
      const idx = state.items.findIndex((it) => it.id === itemId);
      if (idx >= 0) state.items[idx] = updated;
      render();
      if (state.detailId === itemId) renderDetail(updated);
      if (successMsg) toast(successMsg);
    } catch (error) {
      toast(error.message, { error: true });
    }
  }

  async function enrichSingle(item) {
    toast(`正在补全《${item.title}》的封面与简介…`, { sticky: true });
    try {
      const res = await postJSON('/api/enrich', { ids: [item.id], limit: 1 });
      await load();
      toast(res.updated ? `已补全《${item.title}》` : '暂未找到更多可补全的信息');
    } catch (error) {
      toast(error.message, { error: true });
    }
  }

  // ------------------------------------------------------------------ 通用半星打分组件
  function mountRatingWidget(container, initialValue, onChange) {
    let current = Number(initialValue) || 0;
    container.innerHTML = '';

    for (let i = 1; i <= 5; i += 1) {
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = 'rstar';
      btn.dataset.value = String(i);
      btn.setAttribute('aria-label', `${i} 星`);
      btn.innerHTML = `<span class="rstar-fill">${ICON.star}</span>${ICON.star}`;
      container.appendChild(btn);
    }

    const valNode = document.createElement('span');
    valNode.className = 'rating-value';
    container.appendChild(valNode);

    const clearBtn = document.createElement('button');
    clearBtn.type = 'button';
    clearBtn.className = 'rating-clear';
    clearBtn.textContent = '清除';
    container.appendChild(clearBtn);

    function paint(r) {
      qsa('.rstar', container).forEach((star, idx) => {
        const fill = Math.max(0, Math.min(1, r - idx)) * 100;
        qs('.rstar-fill', star).style.width = `${fill}%`;
      });
      valNode.textContent = r ? `${Number(r).toFixed(1).replace('.0', '')} 星` : '未评分';
    }

    function valueFor(event, star) {
      const rect = star.getBoundingClientRect();
      const base = Number(star.dataset.value);
      return (event.clientX - rect.left) < rect.width / 2 ? Math.max(0.5, base - 0.5) : base;
    }

    paint(current);

    container.onclick = (event) => {
      if (event.target === clearBtn) {
        current = 0;
        paint(0);
        onChange(0);
        return;
      }
      const star = event.target.closest('.rstar');
      if (!star) return;
      current = valueFor(event, star);
      paint(current);
      onChange(current);
    };

    container.onmousemove = (event) => {
      const star = event.target.closest('.rstar');
      if (star) paint(valueFor(event, star));
    };

    container.onmouseleave = () => paint(current);

    return { set: (v) => { current = Number(v) || 0; paint(current); } };
  }

  let editorRatingCtrl = null;

  // ------------------------------------------------------------------ 编辑器弹窗
  function currentEditorType() {
    const checked = qs('input[name="f-type"]:checked');
    return checked ? checked.value : 'movie';
  }

  function setField(id, value) {
    const node = els(id);
    if (node) node.value = value ?? '';
  }

  function setTypeRadio(type) {
    const radio = qs(`input[name="f-type"][value="${type}"]`);
    if (radio) radio.checked = true;
  }

  function updateEditorLabels() {
    const type = currentEditorType();
    const reading = ['book', 'manga', 'lightnovel'].includes(type);
    const playing = type === 'game';
    const anime = type === 'anime';
    els('labelCreator').textContent = playing ? '开发商 / 制作组' : (reading ? '作者' : (anime ? '动画制作' : '导演'));
    els('labelExtra').textContent = playing ? '平台 / 发行商' : (reading ? '出版社 / 译者' : (anime ? '话数 / 制作' : '主演'));
    els('labelWatched').textContent = playing ? '游玩时间' : (reading ? '读完时间' : '观看时间');
    qsa('#f-status option').forEach((opt) => {
      opt.textContent = statusLabel(opt.value, type);
    });
  }

  function updateCoverPreview() {
    const url = els('f-cover').value.trim();
    const img = els('coverImg');
    const title = els('f-title').value.trim();
    els('coverInitial').textContent = (title || (currentEditorType() === 'book' ? '书' : '影')).slice(0, 1);
    els('coverPreview').style.cssText = posterVars(title || currentEditorType());
    if (url) {
      if (isPywebview() && isProxiedImage(url)) {
        img.hidden = true;
        img.removeAttribute('src');
        loadCoverInto(img, url);
      } else {
        img.src = imageSrc(url);
        img.hidden = false;
        img.onerror = () => { img.hidden = true; };
      }
    } else {
      img.hidden = true;
      img.removeAttribute('src');
      img.dataset.coverToken = '';
    }
  }

  function updateSourceChip(source, externalRating) {
    els('sourceChip').textContent = SOURCE_LABELS[source] || source || '手动记录';
    if (externalRating) {
      els('doubanScore').textContent = `${Number(externalRating).toFixed(1)} / 10`;
      els('doubanScore').hidden = false;
    } else {
      els('doubanScore').hidden = true;
    }
  }

  function renderEditorSuggestions() {
    const gMap = new Map();
    const tMap = new Map();
    state.items.forEach((item) => {
      genreList(item).forEach((g) => gMap.set(g, (gMap.get(g) || 0) + 1));
      (item.tag_list || []).forEach((t) => tMap.set(t, (tMap.get(t) || 0) + 1));
    });
    const topGenres = [...gMap.entries()].sort((a, b) => b[1] - a[1]).slice(0, 6).map(([g]) => g);
    const topTags = [...tMap.entries()].sort((a, b) => b[1] - a[1]).slice(0, 6).map(([t]) => t);

    els('genreSuggest').innerHTML = topGenres.map((g) => `<button type="button" data-add-genre="${esc(g)}">+ ${esc(g)}</button>`).join('');
    els('tagSuggest').innerHTML = topTags.map((t) => `<button type="button" data-add-tag="${esc(t)}">+ ${esc(t)}</button>`).join('');
  }

  function switchEditorTab(tab) {
    qsa('#editorTabs button').forEach((b) => b.classList.toggle('active', b.dataset.tab === tab));
    qsa('#editorDialog .tab-panel').forEach((p) => { p.hidden = p.dataset.panel !== tab; });
  }

  function openEditor(item = null, meta = null, initialTab = 'review') {
    state.editing = item;
    state.externalRating = item?.external_rating || 0;
    state.rating = item?.rating || 0;

    els('editorForm').reset();
    ['f-title', 'f-original', 'f-year', 'f-creator', 'f-extra', 'f-country',
      'f-genres', 'f-tags', 'f-review', 'f-summary', 'f-quote', 'f-cover', 'f-link', 'f-source-id']
      .forEach((id) => setField(id, ''));
    setField('f-source', 'manual');
    setField('f-watched', item ? toDateTimeLocal(item.watched_at, item.created_at) : nowDateTimeLocal());
    els('f-favorite').checked = false;
    els('f-status').value = 'done';
    setTypeRadio(state.type || 'movie');

    if (item) {
      setTypeRadio(item.type);
      setField('f-title', item.title);
      setField('f-original', item.original_title);
      setField('f-year', item.year || '');
      setField('f-creator', item.creator);
      setField('f-extra', item.extra);
      setField('f-country', item.country);
      setField('f-genres', item.genres);
      setField('f-tags', item.tags);
      setField('f-status', item.status);
      setField('f-watched', toDateTimeLocal(item.watched_at, item.created_at));
      setField('f-review', item.review);
      setField('f-summary', item.summary);
      setField('f-quote', item.quote);
      setField('f-cover', item.cover);
      setField('f-link', item.link);
      setField('f-source', item.source || 'manual');
      setField('f-source-id', item.source_id || '');
      els('f-favorite').checked = Boolean(item.favorite);
      updateSourceChip(item.source, item.external_rating);
    } else {
      updateSourceChip('manual', 0);
    }

    els('btnDelete').hidden = !item?.id;
    els('editorEyebrow').textContent = item?.id ? '编辑档案' : '新增记录';
    els('editorHeading').textContent = item?.id ? `编辑《${item.title}》` : '记一笔';
    switchEditorTab(initialTab);
    updateEditorLabels();
    updateCoverPreview();
    renderEditorSuggestions();
    if (editorRatingCtrl) editorRatingCtrl.set(state.rating);

    if (meta) {
      applyMeta(meta);
    }

    if (!els('editorDialog').open) els('editorDialog').showModal();
    setTimeout(() => {
      if (initialTab === 'review' && item) els('f-review').focus();
      else els('f-title').focus();
    }, 60);
  }

  function applyMeta(meta) {
    const isNew = !state.editing?.id;
    setTypeRadio(meta.type || 'movie');
    setField('f-title', meta.title || '');
    setField('f-original', meta.original_title || '');
    setField('f-year', meta.year || '');
    setField('f-creator', meta.creator || '');
    setField('f-extra', meta.extra || '');
    setField('f-country', meta.country || '');
    setField('f-genres', meta.genres || '');
    setField('f-cover', meta.cover || '');
    setField('f-link', meta.link || '');
    setField('f-summary', meta.summary || '');
    setField('f-source', meta.source || 'douban');
    setField('f-source-id', meta.source_id || '');
    state.externalRating = meta.external_rating || 0;
    if (isNew) {
      els('f-status').value = meta.status || 'wish';
      state.rating = 0;
      if (editorRatingCtrl) editorRatingCtrl.set(0);
    }
    updateEditorLabels();
    updateCoverPreview();
    updateSourceChip(meta.source || 'douban', meta.external_rating);
    els('editorEyebrow').textContent = meta.source === 'bangumi' ? 'Bangumi 元数据' : '豆瓣元数据';
    els('editorHeading').textContent = isNew ? '确认入库信息' : `编辑《${meta.title || state.editing.title}》`;
    if (!els('editorDialog').open) els('editorDialog').showModal();
  }

  function collectEditorPayload() {
    const yearText = els('f-year').value.trim();
    const year = yearText ? Number(yearText.replace(/\D/g, '')) : null;
    return {
      type: currentEditorType(),
      title: els('f-title').value.trim(),
      original_title: els('f-original').value.trim(),
      year: Number.isFinite(year) ? year : null,
      creator: els('f-creator').value.trim(),
      extra: els('f-extra').value.trim(),
      country: els('f-country').value.trim(),
      genres: els('f-genres').value.trim(),
      tags: els('f-tags').value.trim(),
      status: els('f-status').value,
      rating: state.rating,
      watched_at: els('f-watched').value,
      review: els('f-review').value,
      summary: els('f-summary').value,
      quote: els('f-quote').value,
      cover: els('f-cover').value.trim(),
      link: els('f-link').value.trim(),
      source: els('f-source').value || 'manual',
      source_id: els('f-source-id').value,
      favorite: els('f-favorite').checked ? 1 : 0,
      external_rating: state.externalRating || 0,
    };
  }

  async function saveEditor() {
    const payload = collectEditorPayload();
    if (!payload.title) {
      toast('标题不能为空', { error: true });
      els('f-title').focus();
      return;
    }
    const wasEdit = Boolean(state.editing?.id);
    els('btnSave').disabled = true;
    try {
      if (wasEdit) {
        await putJSON(`/api/items/${state.editing.id}`, payload);
      } else {
        await postJSON('/api/items', payload);
      }
      els('editorDialog').close();
      state.editing = null;
      await load();
      toast(wasEdit ? '已保存修改' : '已记入档案');
    } catch (error) {
      toast(error.message, { error: true, duration: 5000 });
    } finally {
      els('btnSave').disabled = false;
    }
  }

  async function deleteItemById(item) {
    if (!item?.id) return;
    if (!confirm(`确定删除《${item.title}》吗？删除后无法恢复。`)) return;
    try {
      await api(`/api/items/${item.id}`, { method: 'DELETE' });
      if (els('editorDialog').open) els('editorDialog').close();
      if (state.detailId === item.id) closeDetail();
      state.editing = null;
      await load();
      toast(`已删除《${item.title}》`);
    } catch (error) {
      toast(error.message, { error: true });
    }
  }

  // ------------------------------------------------------------------ 在线搜索
  function setSearchType(type) {
    state.searchType = type;
    qsa('#doubanType button').forEach((b) => b.classList.toggle('active', b.dataset.type === type));
  }

  function setSearchStatus(html) {
    const node = els('searchStatus');
    node.hidden = !html;
    node.innerHTML = html || '';
  }

  function openSearch(context = 'new') {
    state.searchContext = context;
    els('searchResults').innerHTML = '<p class="search-empty">输入作品名后按 Enter 搜索，或直接粘贴条目链接。</p>';
    setSearchStatus('');
    els('doubanUrl').value = '';
    if (context === 'editor') {
      els('doubanQ').value = els('f-title').value.trim();
      setSearchType(currentEditorType());
    } else {
      els('doubanQ').value = '';
      setSearchType(state.type || 'movie');
    }
    if (!els('searchDialog').open) els('searchDialog').showModal();
    setTimeout(() => els('doubanQ').focus(), 60);
    if (els('doubanQ').value.trim()) doDoubanSearch();
  }

  async function doDoubanSearch() {
    const query = els('doubanQ').value.trim();
    if (!query) {
      els('doubanQ').focus();
      return;
    }
    setSearchStatus('<span class="spinner"></span> 正在检索元数据…');
    els('searchResults').innerHTML = '';
    try {
      const data = await api(`/api/douban/search?q=${encodeURIComponent(query)}&type=${state.searchType}`);
      if (!data.results.length) {
        setSearchStatus('没有找到匹配条目，试试缩短关键词或直接粘贴豆瓣 / Bangumi 链接。');
        return;
      }
      const sourceName = data.source === 'bangumi' ? 'Bangumi' : '豆瓣';
      setSearchStatus(`${data.warning ? `${esc(data.warning)} ` : ''}共找到 ${data.results.length} 条（${sourceName}）。`);
      els('searchResults').innerHTML = data.results.map((r) => {
        const coverTag = r.cover
          ? ((isPywebview() && isProxiedImage(r.cover))
            ? `<img class="result-cover" data-cover="${esc(r.cover)}" alt="" referrerpolicy="no-referrer">`
            : `<img class="result-cover" src="${esc(imageSrc(r.cover))}" alt="" referrerpolicy="no-referrer" onerror="this.style.visibility='hidden'">`)
          : '<span class="result-cover"></span>';
        const sub = [r.year, r.subtitle || r.creator, r.external_rating ? `${r.external_rating} 分` : ''].filter(Boolean).join(' · ');
        return `
          <div class="result-row" data-id="${esc(r.id)}" data-type="${esc(r.type)}" data-media="${esc(r.media || '')}" data-source="${esc(r.source || data.source || '')}">
            <button type="button" class="result-main" data-pick="edit">
              ${coverTag}
              <span class="result-body">
                <strong>${esc(r.title)}</strong>
                <span>${esc(sub || sourceName)}</span>
              </span>
            </button>
            <div class="result-actions">
              <span class="result-badge">${esc(typeLabel(r.type))}</span>
              ${state.searchContext === 'new' ? `<button type="button" class="btn ghost sm" data-pick="wish">+ ${esc(statusLabel('wish', r.type))}</button>` : ''}
            </div>
          </div>`;
      }).join('');
      hydrateCovers(els('searchResults'));
    } catch (error) {
      setSearchStatus(`搜索失败：${esc(error.message)}`);
    }
  }

  async function handleSearchPick(row, mode) {
    const { id, type, media, source } = row.dataset;
    setSearchStatus('<span class="spinner"></span> 正在读取条目详情…');
    try {
      const meta = await api(`/api/douban/subject?type=${encodeURIComponent(type)}&id=${encodeURIComponent(id)}&media=${encodeURIComponent(media || '')}&source=${encodeURIComponent(source || '')}`);
      if (mode === 'wish') {
        await postJSON('/api/items', { ...meta, status: 'wish' });
        await load();
        setSearchStatus(`已直接加入「${statusLabel('wish', meta.type)}」：《${esc(meta.title)}》`);
        toast(`已添加《${meta.title}》到${statusLabel('wish', meta.type)}`);
        return;
      }
      els('searchDialog').close();
      if (els('editorDialog').open) applyMeta(meta);
      else openEditor(null, meta);
      toast(`已填入《${meta.title}》的基础信息`);
    } catch (error) {
      setSearchStatus(`读取失败：${esc(error.message)}`);
    }
  }

  async function fetchDoubanUrl() {
    const url = els('doubanUrl').value.trim();
    if (!url) {
      els('doubanUrl').focus();
      return;
    }
    setSearchStatus('<span class="spinner"></span> 正在解析条目链接…');
    try {
      const meta = await api(`/api/douban/subject?url=${encodeURIComponent(url)}&type=${state.searchType}`);
      els('searchDialog').close();
      if (els('editorDialog').open) applyMeta(meta);
      else openEditor(null, meta);
      toast(`已读取《${meta.title}》`);
    } catch (error) {
      setSearchStatus(`读取失败：${esc(error.message)}`);
    }
  }

  // ------------------------------------------------------------------ 题材管理
  async function refreshGenreManager() {
    const data = await api('/api/genres');
    const genres = data.genres || [];
    const list = els('genreManagerList');
    if (!genres.length) {
      list.innerHTML = '<p class="hint">还没有题材，可在上方新增或在记录中直接填写。</p>';
      return;
    }
    list.innerHTML = genres.map((g) => `
      <div class="genre-row" data-name="${esc(g.name)}">
        <input class="genre-row-input" value="${esc(g.name)}" maxlength="60" aria-label="题材名称">
        <span class="genre-count">${g.count} 条</span>
        <button type="button" class="btn quiet" data-action="save">重命名</button>
        <button type="button" class="btn quiet danger-text" data-action="delete">移除</button>
      </div>`).join('');
  }

  async function openGenreManager() {
    if (!els('genreDialog').open) els('genreDialog').showModal();
    try {
      await refreshGenreManager();
    } catch (error) {
      toast(error.message, { error: true });
    }
  }

  async function addGenreFromInput() {
    const input = els('genreNew');
    const name = input.value.trim();
    if (!name) { input.focus(); return; }
    try {
      await postJSON('/api/genres', { name });
      input.value = '';
      await refreshGenreManager();
      toast(`已添加题材：${name}`);
    } catch (error) {
      toast(error.message, { error: true });
    }
  }

  async function saveGenreRow(row) {
    const oldName = row.dataset.name;
    const newName = qs('.genre-row-input', row).value.trim();
    if (!newName || newName === oldName) return;
    try {
      const res = await putJSON('/api/genres', { old: oldName, new: newName });
      await load();
      await refreshGenreManager();
      toast(`已重命名为「${newName}」，同步更新 ${res.renamed || 0} 条记录`);
    } catch (error) {
      toast(error.message, { error: true });
    }
  }

  async function deleteGenreRow(row) {
    const name = row.dataset.name;
    if (!confirm(`从自定义类别中移除「${name}」？已有作品记录不会被删除。`)) return;
    try {
      const res = await api(`/api/genres?name=${encodeURIComponent(name)}`, { method: 'DELETE' });
      await refreshGenreManager();
      const note = res.still_used ? `（仍有 ${res.still_used} 条记录使用）` : '';
      toast(`已移除题材：${name}${note}`);
    } catch (error) {
      toast(error.message, { error: true });
    }
  }

  // ------------------------------------------------------------------ 批量导入 / 补全 / 示例
  function importParams(dryRun) {
    return new URLSearchParams({
      dry_run: dryRun ? '1' : '0',
      type: els('importType').value,
      status: els('importStatus').value,
      mode: els('importMode').value,
      filename: state.importFilename || '',
    });
  }

  async function postImport(dryRun) {
    const params = importParams(dryRun);
    if (state.importBytes) {
      return api(`/api/import?${params}`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/octet-stream' },
        body: state.importBytes,
      });
    }
    const text = els('importText').value;
    if (!text.trim()) throw new Error('请先选择文件，或粘贴 CSV / JSON 内容');
    return postJSON(`/api/import?${params}`, { text, filename: state.importFilename || 'pasted.csv' });
  }

  function renderImportPreview(data) {
    const chips = `
      <div class="import-stats">
        <span>识别为 <b>${esc(data.type_label)}</b></span>
        <span>格式 <b>${esc(String(data.format).toUpperCase())}</b></span>
        <span>共 <b>${data.total}</b> 条</span>
        <span>新增 <b>${data.created}</b></span>
        <span>更新 <b>${data.updated}</b></span>
        <span>跳过 <b>${data.skipped}</b></span>
      </div>`;
    const rows = (data.preview || []).map((r) => `
      <tr>
        <td><span class="st ${r.action}">${r.action === 'create' ? '新增' : r.action === 'update' ? '更新' : '跳过'}</span></td>
        <td>${esc(r.title)}</td>
        <td>${r.year || ''}</td>
        <td>${esc(r.creator || '')}</td>
        <td>${r.rating ? `${r.rating} ★` : '—'}</td>
        <td>${esc(statusLabel(r.status, r.type))}</td>
      </tr>`).join('');
    const table = rows ? `
      <div class="import-table-wrap">
        <table class="import-table">
          <thead><tr><th>操作</th><th>标题</th><th>年份</th><th>作者 / 导演</th><th>评分</th><th>状态</th></tr></thead>
          <tbody>${rows}</tbody>
        </table>
      </div>` : '';
    const warnings = (data.warnings || []).map((w) => `<p class="import-warn">${esc(w)}</p>`).join('');
    els('importPreview').innerHTML = chips + warnings + table;
    els('btnDoImport').disabled = data.total === 0;
  }

  async function previewImport() {
    els('btnPreview').disabled = true;
    els('importSummary').textContent = '正在解析…';
    try {
      const data = await postImport(true);
      state.importPreview = data;
      renderImportPreview(data);
      els('importSummary').textContent = data.preview?.length ? `预览前 ${data.preview.length} 条，确认后写入本机。` : '';
    } catch (error) {
      els('importSummary').textContent = '';
      els('importPreview').innerHTML = `<p class="import-warn">${esc(error.message)}</p>`;
    } finally {
      els('btnPreview').disabled = false;
    }
  }

  async function doImport() {
    if (state.importing) return;
    state.importing = true;
    els('btnDoImport').disabled = true;
    els('btnDoImport').textContent = '导入中…';
    try {
      const data = await postImport(false);
      els('importDialog').close();
      resetImport();
      await load();
      toast(`导入完成：新增 ${data.created}、更新 ${data.updated}、跳过 ${data.skipped}`);
      if (els('importEnrich').checked) {
        els('importEnrich').checked = false;
        await enrichAll();
      }
    } catch (error) {
      toast(error.message, { error: true, duration: 5000 });
    } finally {
      state.importing = false;
      els('btnDoImport').textContent = '确认导入';
      els('btnDoImport').disabled = false;
    }
  }

  function resetImport() {
    state.importBytes = null;
    state.importFilename = '';
    state.importPreview = null;
    els('importFile').value = '';
    els('importFileName').textContent = '';
    els('importText').value = '';
    els('importPreview').innerHTML = '';
    els('importSummary').textContent = '';
    els('btnDoImport').disabled = true;
  }

  async function handleFile(file) {
    if (!file) return;
    state.importBytes = await file.arrayBuffer();
    state.importFilename = file.name;
    els('importFileName').textContent = `${file.name} · ${(file.size / 1024).toFixed(1)} KB`;
    await previewImport();
  }

  async function enrichAll() {
    const missing = state.items.filter((i) => !i.summary || !i.cover).length;
    if (!missing) {
      toast('所有记录都已经有封面和简介了');
      return;
    }
    const node = toast(`正在补全封面与简介… 0 / ${missing}`, { sticky: true });
    let processed = 0;
    let updated = 0;
    let errors = 0;
    let remaining = missing;
    for (let round = 0; round < 12; round += 1) {
      try {
        const data = await postJSON('/api/enrich', { limit: 5 });
        processed += data.details.length;
        updated += data.updated;
        errors += data.failed;
        remaining = data.remaining;
        node.textContent = `正在补全… 已处理 ${Math.min(processed, missing)} / ${missing}，更新 ${updated} 条`;
        if (data.remaining <= 0 || (data.updated === 0 && data.failed > 0)) break;
      } catch (error) {
        node.textContent = `补全中断：${error.message}`;
        break;
      }
    }
    await load();
    const errText = errors ? `，${errors} 条失败` : '';
    const restText = remaining > 0 ? `，还剩 ${remaining} 条可稍后继续` : '';
    toast(`补全完成：更新 ${updated} 条${errText}${restText}`);
  }

  async function loadDemo() {
    try {
      const res = await postJSON('/api/demo', {});
      await load();
      toast(`已载入 ${res.created || 0} 条示例作品`);
    } catch (error) {
      toast(error.message, { error: true });
    }
  }

  // ------------------------------------------------------------------ 主题与窗口
  function applyTheme(theme) {
    const dark = theme === 'dark';
    document.documentElement.dataset.theme = dark ? 'dark' : 'light';
    els('themeLabel').textContent = dark ? '日间' : '夜间';
    if (isPywebview()) {
      try { window.pywebview.api.set_titlebar_theme(dark ? 'dark' : 'light'); } catch (_) {}
    }
  }

  // ------------------------------------------------------------------ 事件绑定
  function bindEvents() {
    // 侧边栏介质导航
    qsa('#typeNav .nav-item').forEach((btn) => {
      btn.addEventListener('click', () => {
        state.type = btn.dataset.type;
        state.favoriteOnly = false;
        state.statsOpen = false;
        render();
      });
    });

    // 快捷视图
    els('btnFavFilter').addEventListener('click', () => {
      state.favoriteOnly = !state.favoriteOnly;
      state.statsOpen = false;
      render();
    });

    els('btnGenres').addEventListener('click', () => {
      state.groupByGenre = !state.groupByGenre;
      state.statsOpen = false;
      render();
    });

    els('btnStats').addEventListener('click', () => {
      state.statsOpen = !state.statsOpen;
      render();
    });

    // 状态与标签筛选
    qsa('#statusChips .pill').forEach((btn) => {
      btn.addEventListener('click', () => {
        state.status = btn.dataset.status;
        state.statsOpen = false;
        render();
      });
    });

    els('tagCloud').addEventListener('click', (event) => {
      const btn = event.target.closest('[data-tag]');
      if (!btn) return;
      state.tag = state.tag === btn.dataset.tag ? '' : btn.dataset.tag;
      state.statsOpen = false;
      render();
    });

    // 搜索与排序
    let searchTimer = null;
    els('searchInput').addEventListener('input', (event) => {
      const val = event.target.value;
      els('btnClearSearch').hidden = !val;
      clearTimeout(searchTimer);
      searchTimer = setTimeout(() => {
        state.q = val;
        state.statsOpen = false;
        render();
      }, 120);
    });

    els('btnClearSearch').addEventListener('click', () => {
      els('searchInput').value = '';
      els('btnClearSearch').hidden = true;
      state.q = '';
      render();
      els('searchInput').focus();
    });

    els('sortSelect').addEventListener('change', (event) => {
      state.sort = event.target.value;
      render();
    });

    qsa('#viewToggle button').forEach((btn) => {
      btn.addEventListener('click', () => {
        state.view = btn.dataset.view;
        try { localStorage.setItem('medialog-view', state.view); } catch (_) {}
        qsa('#viewToggle button').forEach((b) => b.classList.toggle('active', b === btn));
        render();
      });
    });

    qsa('#groupToggle button').forEach((btn) => {
      btn.addEventListener('click', () => {
        state.groupByGenre = btn.dataset.group === 'genre';
        state.statsOpen = false;
        render();
      });
    });

    // 活跃筛选条移除
    els('activeFilters').addEventListener('click', (event) => {
      if (event.target.closest('#btnClearAllFilters')) {
        clearAllFilters();
        return;
      }
      const btn = event.target.closest('[data-clear]');
      if (!btn) return;
      const key = btn.dataset.clear;
      if (key === 'favoriteOnly') state.favoriteOnly = false;
      else if (key === 'q') {
        state.q = '';
        els('searchInput').value = '';
        els('btnClearSearch').hidden = true;
      } else {
        state[key] = '';
      }
      render();
    });

    // 卡片点击 → 打开详情抽屉；双击 → 直接编辑
    function handleCardClick(event, openEditDirectly = false) {
      const card = event.target.closest('.card');
      if (!card) return;
      const item = state.items.find((entry) => String(entry.id) === card.dataset.id);
      if (!item) return;
      if (openEditDirectly) openEditor(item);
      else openDetail(item);
    }

    els('grid').addEventListener('click', (e) => handleCardClick(e, false));
    els('grid').addEventListener('dblclick', (e) => handleCardClick(e, true));

    // 题材书架交互
    els('genreView').addEventListener('click', (event) => {
      if (event.target.closest('#btnManageGenres, #btnManageGenresEmpty')) {
        openGenreManager();
        return;
      }
      if (event.target.closest('#btnToggleAllGenres')) {
        const allGenres = qsa('.genre-group', els('genreView')).map((el) => el.dataset.genre);
        const allCollapsed = allGenres.every((g) => state.collapsedGenres.has(g));
        if (allCollapsed) state.collapsedGenres.clear();
        else allGenres.forEach((g) => state.collapsedGenres.add(g));
        render();
        return;
      }
      const head = event.target.closest('.genre-head');
      if (head) {
        const g = head.dataset.genre;
        if (state.collapsedGenres.has(g)) state.collapsedGenres.delete(g);
        else state.collapsedGenres.add(g);
        render();
        return;
      }
      handleCardClick(event, false);
    });

    // 统计页标签直达
    els('statsView').addEventListener('click', (event) => {
      const btn = event.target.closest('[data-stat-tag]');
      if (!btn) return;
      state.tag = btn.dataset.statTag;
      state.statsOpen = false;
      render();
    });

    // 详情抽屉事件
    els('drawerBackdrop').addEventListener('click', closeDetail);
    els('drawerCloseBtn').addEventListener('click', closeDetail);

    els('drawerEditBtn').addEventListener('click', () => {
      const item = state.items.find((i) => i.id === state.detailId);
      if (item) openEditor(item);
    });

    els('drawerFavBtn').addEventListener('click', () => {
      const item = state.items.find((i) => i.id === state.detailId);
      if (!item) return;
      const next = item.favorite ? 0 : 1;
      quickPatchItem(item.id, { favorite: next }, next ? '已加入特别喜欢' : '已取消特别喜欢');
    });

    els('drawerBody').addEventListener('click', (event) => {
      const item = state.items.find((i) => i.id === state.detailId);
      if (!item) return;

      const stBtn = event.target.closest('[data-quick-status]');
      if (stBtn) {
        const nextStatus = stBtn.dataset.quickStatus;
        if (nextStatus !== item.status) {
          quickPatchItem(item.id, { status: nextStatus }, `状态已改为「${statusLabel(nextStatus, item.type)}」`);
        }
        return;
      }

      if (event.target.closest('#drawerWriteReview')) {
        openEditor(item, null, 'review');
        return;
      }

      const tagBtn = event.target.closest('[data-drawer-tag]');
      if (tagBtn) {
        state.tag = tagBtn.dataset.drawerTag;
        state.statsOpen = false;
        closeDetail();
        render();
        return;
      }

      const genreBtn = event.target.closest('[data-drawer-genre]');
      if (genreBtn) {
        state.groupByGenre = true;
        state.statsOpen = false;
        closeDetail();
        render();
      }
    });

    els('drawerFoot').addEventListener('click', (event) => {
      const item = state.items.find((i) => i.id === state.detailId);
      if (!item) return;
      if (event.target.closest('#drawerDeleteBtn')) deleteItemById(item);
      if (event.target.closest('#drawerEnrichBtn')) enrichSingle(item);
    });

    // 顶部与空状态按钮
    els('btnAdd').addEventListener('click', () => openEditor(null));
    els('btnOnline').addEventListener('click', () => openSearch('new'));
    els('emptySearch').addEventListener('click', () => openSearch('new'));
    els('emptyAdd').addEventListener('click', () => openEditor(null));
    els('emptyDemo').addEventListener('click', loadDemo);

    // 弹窗通用关闭
    qsa('[data-close]').forEach((btn) => {
      btn.addEventListener('click', () => btn.closest('dialog')?.close());
    });
    qsa('dialog.dialog').forEach((dialog) => {
      dialog.addEventListener('click', (event) => {
        if (event.target === dialog) dialog.close();
      });
    });

    // 编辑器表单事件
    els('editorForm').addEventListener('submit', (event) => {
      event.preventDefault();
      saveEditor();
    });
    els('btnDelete').addEventListener('click', () => deleteItemById(state.editing));
    els('btnSearchFromEditor').addEventListener('click', () => openSearch('editor'));

    qsa('input[name="f-type"]').forEach((radio) => {
      radio.addEventListener('change', () => {
        updateEditorLabels();
        updateCoverPreview();
      });
    });

    els('f-cover').addEventListener('input', updateCoverPreview);
    els('f-title').addEventListener('input', () => {
      els('coverInitial').textContent = (els('f-title').value.trim() || '影').slice(0, 1);
    });

    qsa('#editorTabs button').forEach((btn) => {
      btn.addEventListener('click', () => switchEditorTab(btn.dataset.tab));
    });

    // 快捷追加题材 / 标签
    els('genreSuggest').addEventListener('click', (event) => {
      const btn = event.target.closest('[data-add-genre]');
      if (!btn) return;
      const g = btn.dataset.addGenre;
      const existing = genreList({ genres: els('f-genres').value });
      if (!existing.includes(g)) {
        existing.push(g);
        els('f-genres').value = existing.join(' / ');
      }
    });

    els('tagSuggest').addEventListener('click', (event) => {
      const btn = event.target.closest('[data-add-tag]');
      if (!btn) return;
      const t = btn.dataset.addTag;
      const existing = els('f-tags').value.split(/[,，、;；|/]/).map((s) => s.trim()).filter(Boolean);
      if (!existing.includes(t)) {
        existing.push(t);
        els('f-tags').value = existing.join(', ');
      }
    });

    // 在线搜索事件
    qsa('#doubanType button').forEach((btn) => {
      btn.addEventListener('click', () => setSearchType(btn.dataset.type));
    });
    els('btnDoubanSearch').addEventListener('click', doDoubanSearch);
    els('doubanQ').addEventListener('keydown', (event) => {
      if (event.key === 'Enter') {
        event.preventDefault();
        doDoubanSearch();
      }
    });
    els('searchResults').addEventListener('click', (event) => {
      const pickBtn = event.target.closest('[data-pick]');
      if (!pickBtn) return;
      const row = pickBtn.closest('.result-row');
      if (row) handleSearchPick(row, pickBtn.dataset.pick);
    });
    els('btnDoubanUrl').addEventListener('click', fetchDoubanUrl);

    // 题材管理事件
    els('btnAddGenre').addEventListener('click', addGenreFromInput);
    els('genreNew').addEventListener('keydown', (event) => {
      if (event.key === 'Enter') {
        event.preventDefault();
        addGenreFromInput();
      }
    });
    els('genreManagerList').addEventListener('click', (event) => {
      const btn = event.target.closest('[data-action]');
      if (!btn) return;
      const row = btn.closest('.genre-row');
      if (!row) return;
      if (btn.dataset.action === 'save') saveGenreRow(row);
      if (btn.dataset.action === 'delete') deleteGenreRow(row);
    });

    // 侧边栏底部工具
    els('btnImport').addEventListener('click', () => {
      resetImport();
      els('importDialog').showModal();
    });
    els('btnExport').addEventListener('click', () => els('exportDialog').showModal());
    els('btnEnrich').addEventListener('click', enrichAll);
    els('btnTheme').addEventListener('click', () => {
      const next = document.documentElement.dataset.theme === 'dark' ? 'light' : 'dark';
      try { localStorage.setItem('medialog-theme', next); } catch (_) {}
      applyTheme(next);
    });

    els('btnDataFolder').addEventListener('click', async () => {
      if (!hasBridge()) return;
      if (nativePost('open-data-folder')) return;
      try {
        const res = await window.pywebview.api.open_data_folder();
        if (res?.error) throw new Error(res.error);
      } catch (error) {
        toast(error.message, { error: true });
      }
    });

    // 导入交互
    qsa('#importTabs button').forEach((btn) => {
      btn.addEventListener('click', () => {
        qsa('#importTabs button').forEach((b) => b.classList.toggle('active', b === btn));
        qsa('#importDialog [data-panel]').forEach((p) => { p.hidden = p.dataset.panel !== btn.dataset.tab; });
      });
    });
    els('importFile').addEventListener('change', (e) => handleFile(e.target.files[0]));
    const dropzone = els('dropzone');
    ['dragenter', 'dragover'].forEach((ev) => dropzone.addEventListener(ev, (e) => {
      e.preventDefault();
      dropzone.classList.add('dragover');
    }));
    ['dragleave', 'drop'].forEach((ev) => dropzone.addEventListener(ev, (e) => {
      e.preventDefault();
      dropzone.classList.remove('dragover');
    }));
    dropzone.addEventListener('drop', (e) => {
      const file = e.dataTransfer?.files?.[0];
      if (file) handleFile(file);
    });
    els('btnPreview').addEventListener('click', previewImport);
    els('btnDoImport').addEventListener('click', doImport);

    // 桌面端导出适配
    qsa('a[href^="/api/export"]').forEach((anchor) => {
      anchor.addEventListener('click', async (event) => {
        if (!isPywebview()) return;
        event.preventDefault();
        const format = (anchor.getAttribute('href') || '').includes('json') ? 'json' : 'csv';
        try {
          const res = await window.pywebview.api.save_export(format);
          if (res?.path) toast(`已导出到：${res.path}`, { duration: 6000 });
        } catch (error) {
          toast(error.message, { error: true });
        }
      });
    });

    // 原生窗口按钮与拖拽
    qsa('#windowControls button').forEach((btn) => {
      btn.addEventListener('click', () => {
        const action = btn.dataset.window;
        if (nativePost(action)) return;
        if (!hasPywebview()) return;
        if (action === 'minimize') window.pywebview.api.window_minimize();
        if (action === 'maximize') window.pywebview.api.window_toggle_maximize();
        if (action === 'close') window.pywebview.api.window_close();
      });
    });

    els('windowDrag').addEventListener('mousedown', (event) => {
      if (!hasBridge() || event.button !== 0) return;
      event.preventDefault();
      nativePost('drag');
    });

    els('windowDrag').addEventListener('dblclick', () => {
      if (nativePost('maximize')) return;
      if (hasPywebview()) window.pywebview.api.window_toggle_maximize();
    });

    // 全局快捷键
    document.addEventListener('keydown', (event) => {
      const typing = ['INPUT', 'TEXTAREA', 'SELECT'].includes(document.activeElement?.tagName);
      const dialogOpen = Boolean(qs('dialog[open]'));

      if (event.key === 'Escape' && !dialogOpen && state.detailId !== null) {
        closeDetail();
        return;
      }
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'k' && !dialogOpen) {
        event.preventDefault();
        els('searchInput').focus();
        els('searchInput').select();
        return;
      }
      if (event.key === '/' && !typing && !dialogOpen) {
        event.preventDefault();
        els('searchInput').focus();
        return;
      }
      if (event.key.toLowerCase() === 'n' && !typing && !dialogOpen) {
        event.preventDefault();
        openEditor(null);
        return;
      }
      if ((event.ctrlKey || event.metaKey) && event.key === 'Enter' && els('editorDialog').open) {
        event.preventDefault();
        saveEditor();
      }
    });
  }

  // ------------------------------------------------------------------ 启动入口
  async function init() {
    editorRatingCtrl = mountRatingWidget(els('ratingInput'), 0, (r) => { state.rating = r; });
    bindEvents();

    const savedTheme = (() => {
      try { return localStorage.getItem('medialog-theme'); } catch (_) { return null; }
    })();
    applyTheme(savedTheme === 'dark' ? 'dark' : 'light');

    try {
      const savedView = localStorage.getItem('medialog-view');
      if (savedView === 'grid' || savedView === 'list') {
        state.view = savedView;
        qsa('#viewToggle button').forEach((b) => b.classList.toggle('active', b.dataset.view === savedView));
      }
    } catch (_) {}

    if (isDesktop()) {
      document.body.classList.add('desktop');
      els('btnDataFolder').hidden = false;
      els('browserBackupLink').hidden = true;
    }

    await load();
  }

  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', init);
  } else {
    init();
  }
})();
