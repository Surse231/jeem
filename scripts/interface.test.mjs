import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';

const source = readFileSync(new URL('../web/src/renderer/interface.js', import.meta.url), 'utf8');

function fixture(values = {}, playlists = []) {
  const data = new Map(Object.entries(values));
  const localStorage = {
    getItem: k => data.get(k) ?? null,
    setItem: (k,v) => data.set(k,String(v)),
    removeItem: k => data.delete(k)
  };
  class Element {
    constructor() {
      this.children = [];
      this.dataset = {};
      this.value = '';
      this.classList = { toggle() {} };
    }
    append(...children) { this.children.push(...children); }
    add(option) { this.append(option); }
    replaceChildren() { this.children = []; }
    setAttribute(k,v) { this[k] = v; }
    before() {}
    get firstChild() { return this.children[0]; }
    focus() {}
    showModal() { this.open = true; }
    close() { this.open = false; }
  }
  const els = {
    '#playlists-page-list':new Element(),
    '#playlists-page-search':new Element(),
    '.ui-library-tools':new Element()
  };
  const document = {
    documentElement:new Element(), body:new Element(),
    createElement:()=>new Element(), querySelector:s=>els[s]
  };
  const context = { document, localStorage, window:{}, Option:class {}, crypto };
  vm.runInNewContext(source,context);
  const ui = context.window.JeemUI;
  const render = () => ui.playlists({get:()=>playlists,cover(){},pinned:id=>id===3});
  const ids = () => els['#playlists-page-list'].children.map(el=>el.dataset.playlistId).filter(Boolean);
  const submit = value => {
    const form = document.body.children.at(-1).children[0];
    form.children[1].value = value;
    form.onsubmit({preventDefault(){}});
    return form.children[2].textContent;
  };
  return {ui,data,render,ids,els,submit,root:document.documentElement};
}

test('Read unknown styles safely, keeping unrelated preferences', () => {
  const {ui,data,root} = fixture({jeem_ui_style:'invalid',jeem_theme_accent:'#abc'});
  ui.sync();
  assert.equal(root.dataset.uiStyle,'flow');
  for (const style of ['studio','flow','minimal','glass']) {
    data.set('jeem_ui_style',style);
    ui.sync();
    assert.equal(root.dataset.uiStyle,style);
  }
  assert.equal(data.get('jeem_theme_accent'),'#abc');
});

test('Count time only once, tolerate unavailable lengths and localize counts', () => {
  const {ui} = fixture({jeem_ui_lang:'ru'});
  assert.equal(ui.duration([]).label,'—');
  assert.equal(ui.duration([{duration:3600,durationMs:3600000},{durationMs:61000},{}]).label,'≈ 1:01:01');
  assert.deepEqual([1,2,5,11,21,24].map(ui.count),['1 трек','2 трека','5 треков','11 треков','21 трек','24 трека']);
});

const lists = [{id:1,name:'Beta',tracks:[{durationMs:60000}]},{id:'two',name:'Alpha',tracks:[{duration:2},{duration:4}]},{id:3,name:'Pinned',tracks:[]}];
test('Keep pins first, sort stably and leave the original library intact', () => {
  const {render,ids,data} = fixture({jeem_recent_playlist_ids:'["two"]'},lists);
  for (const sort of ['recent','name','tracks','duration']) {
    data.set('jeem_playlist_sort',sort);
    render();
    assert.deepEqual(ids(),sort === 'duration' ? ['3','1','two'] : ['3','two','1']);
  }
  assert.deepEqual(lists.map(p=>p.id),[1,'two',3]);
});

test('Restore folders, reject duplicates, search globally and return contents on removal', () => {
  const {render,ids,els,ui,submit,data} = fixture({},lists);
  render();
  const create = () => els['.ui-library-tools'].children[0].onclick();
  create();
  assert.ok(submit('  '));
  submit('Jazz');
  create();
  assert.ok(submit(' jazz '));
  submit('Soul');
  const key = 'jeem_playlist_folders_v1';
  const folder = JSON.parse(data.get(key)).folders[0];
  ui.move(1);
  submit(folder.id);
  assert.deepEqual(ids(),['3','two']);
  els['#playlists-page-search'].value = 'beta';
  render();
  assert.deepEqual(ids(),['1']);
  const fresh = fixture(Object.fromEntries(data),lists);
  fresh.render();
  assert.deepEqual(fresh.ids(),['3','two']);
  const row = fresh.els['#playlists-page-list'].children[1];
  row.children[2].onclick();
  fresh.submit('');
  assert.deepEqual(fresh.ids(),['3','1','two']);
  assert.equal(JSON.parse(fresh.data.get(key)).folders.length,1);
});

test('Missing folders and corrupt storage do not hide playlists', () => {
  for (const self of ['{','null','{"version":1,"folders":[],"links":{"1":"missing"}}']) {
    const {render,ids} = fixture({jeem_playlist_folders_v1:self},lists);
    render();
    assert.deepEqual(ids(),['3','1','two']);
  }
});

test('Play and pause morph icon uses a single stroke-free path and opaque solid button colors', () => {
  const html = readFileSync(new URL('../web/src/renderer/index.html', import.meta.url), 'utf8');
  const stylesCss = readFileSync(new URL('../web/src/renderer/styles.css', import.meta.url), 'utf8');
  const interfaceCss = readFileSync(new URL('../web/src/renderer/interface.css', import.meta.url), 'utf8');

  assert.doesNotMatch(html, /morph-path-[12]/);
  assert.equal(html.match(/class="morph-path"/g)?.length, 2);

  assert.doesNotMatch(stylesCss, /\.morph-path-[12]\b/);
  assert.match(stylesCss, /\.play-pause-morph path\s*\{[^}]*stroke:\s*none\s*!important/s);
  const playPath = stylesCss.match(/\.play-pause-morph \.morph-path\s*\{\s*d:\s*path\("([^"]+)"\)/)?.[1];
  const pausePath = stylesCss.match(/\.btn-play-pause\.playing \.play-pause-morph \.morph-path\s*\{\s*d:\s*path\("([^"]+)"\)/)?.[1];
  assert.ok(playPath && pausePath);
  const cmds = d => d.match(/[MLCZ]/g)?.join(' ');
  assert.equal(cmds(playPath), cmds(pausePath));

  assert.match(interfaceCss, /--ui-base-solid:/);
  assert.match(interfaceCss, /#playbar #btn-play-pause #play-icon\s*\{[^}]*color:var\(--ui-base-solid/);
});


