import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';

const source = readFileSync(new URL('../web/src/renderer/social.js', import.meta.url), 'utf8');

async function fixture(ranked) {
  const calls = [];
  const root = {querySelector:()=>({}),addEventListener(){}};
  const window = {electronAPI:{socialIdentity:async()=> 'a'.repeat(64)}};
  const env = {
    window, AbortSignal, setInterval(){}, document:{getElementById:()=>root},
    fetch:async (url, options)=>{
      const {action,args} = JSON.parse(options.body);
      calls.push({action,args});
      return {ok:true,json:async()=>({id:'test',nick:'Test',ranked})};
    }
  };
  vm.runInNewContext(source,env);
  await new Promise(resolve=>setImmediate(resolve));
  return {calls,social:window.JeemSocial};
}

test('The cloud receives no listening data before opt-in', async()=>{
  const {calls,social}=await fixture(false);
  for(let i=0;i<100;i++) social.listen(1,i===29);
  assert.deepEqual(calls,[{action:'me',args:{}}]);
});

test('Only durations and play counts leave the player after opt-in', async()=>{
  const {calls,social}=await fixture(true);
  for(let i=0;i<30;i++) social.listen(1,i===29);
  assert.deepEqual(calls[1],{action:'listen',args:{seconds:30,plays:1}});
  assert.equal(calls.length,2);
});
