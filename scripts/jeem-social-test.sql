begin;
set local role anon;
do $$
declare
 a text:=replace(gen_random_uuid()::text,'-','')||replace(gen_random_uuid()::text,'-','');
 b text:=a||'';
 c text:=a||'';
 d text:=a||'';
 pa jsonb; pb jsonb; pc jsonb; r jsonb;
begin
 b:=replace(gen_random_uuid()::text,'-','')||right(a,32);
 c:=replace(gen_random_uuid()::text,'-','')||right(a,32);
 d:=replace(gen_random_uuid()::text,'-','')||right(a,32);
 pa:=public.jeem_social(a,'create','{"nick":"  Test   A  "}');
 if pa->>'nick' is distinct from 'Test A' then raise exception 'nick_normalize_failed'; end if;
 if (pa->>'code')::bigint < 0 then raise exception 'code_seq_failed'; end if;
 pb:=public.jeem_social(b,'create','{"nick":"Глеб Ланской"}');
 if (pb->>'code')::bigint <> (pa->>'code')::bigint + 1 then raise exception 'code_increment_failed'; end if;
 pc:=public.jeem_social(c,'create','{"nick":"Max 455"}');

 -- Find by sequential #code (including 1-digit codes)
 r:=public.jeem_social(c,'find',jsonb_build_object('query','#'||(pa->>'code')));
 if jsonb_array_length(r)<>1 or r->0->>'id' is distinct from (pa->>'id') then raise exception 'find_by_hash_code_failed'; end if;
 r:=public.jeem_social(c,'find',jsonb_build_object('query',pa->>'code'));
 if r->0->>'id' is distinct from (pa->>'id') then raise exception 'find_by_num_code_failed'; end if;

 -- Nickname filter rejections
 begin
   perform public.jeem_social(d,'create','{"nick":"x"}');
   raise exception 'accepted_short';
 exception when others then if sqlerrm<>'nick_length' then raise; end if; end;

 begin
   perform public.jeem_social(d,'create','{"nick":"t.me/spam_channel"}');
   raise exception 'accepted_link';
 exception when others then if sqlerrm<>'nick_link' then raise; end if; end;

 begin
   perform public.jeem_social(d,'create','{"nick":"Jееm Official"}');
   raise exception 'accepted_reserved';
 exception when others then if sqlerrm<>'nick_reserved' then raise; end if; end;

 begin
   perform public.jeem_social(d,'create','{"nick":"User #0"}');
   raise exception 'accepted_spoof_user_code';
 exception when others then if sqlerrm<>'nick_reserved' then raise; end if; end;

 begin
   perform public.jeem_social(d,'create','{"nick":"п13д@"}');
   raise exception 'accepted_profane_ru';
 exception when others then if sqlerrm<>'nick_profane' then raise; end if; end;

 begin
   perform public.jeem_social(d,'create','{"nick":"f u c k"}');
   raise exception 'accepted_profane_en';
 exception when others then if sqlerrm<>'nick_profane' then raise; end if; end;

 perform public.jeem_social(a,'invite',jsonb_build_object('peer',pb->>'id'));
 perform public.jeem_social(b,'accept',jsonb_build_object('peer',pa->>'id'));
 perform public.jeem_social(b,'profile','{"nick":"Глеб Ланской","banner":"data:image/webp;base64,UklGRh4AAABXRUJQVlA4TBEAAAAvAAAAAAfQ//73v/+BiOh/AAA="}');
 r:=public.jeem_social(a,'peer',jsonb_build_object('peer',pb->>'id'));
 if r->>'relation' is distinct from 'friend' or (r->>'code')::bigint <> (pb->>'code')::bigint then raise exception 'friend_relation_failed'; end if;
 if r->>'banner' is distinct from 'data:image/webp;base64,UklGRh4AAABXRUJQVlA4TBEAAAAvAAAAAAfQ//73v/+BiOh/AAA=' then raise exception 'peer_banner_failed'; end if;
 begin
   perform public.jeem_social(b,'profile','{"nick":"Глеб Ланской","banner":"https://evil.example/banner.png"}');
   raise exception 'accepted_external_banner';
 exception when others then null; end;
 perform public.jeem_social(b,'profile','{"nick":"Глеб Ланской","banner":""}');
 perform public.jeem_social(b,'remove',jsonb_build_object('peer',pa->>'id'));

 -- Showcase URL SSRF/CSRF rejections & valid https:// acceptance
 perform public.jeem_social(a,'profile','{"nick":"Test A","ranked":true,"share_profile":true}');

 begin
   perform public.jeem_social(a,'showcase','{"data":{"nowPlaying":{"title":"T","cover":"http://127.0.0.1:38472/api/clear-offline-library"}}}');
   raise exception 'accepted_loopback_http';
 exception when others then if sqlerrm<>'invalid_url' then raise; end if; end;

 begin
   perform public.jeem_social(a,'showcase','{"data":{"nowPlaying":{"title":"T","cover":"https://localhost:38472/x.png"}}}');
   raise exception 'accepted_localhost';
 exception when others then if sqlerrm<>'invalid_url' then raise; end if; end;

 begin
   perform public.jeem_social(a,'showcase','{"data":{"nowPlaying":{"title":"T","cover":"https://192.168.1.10/x.png"}}}');
   raise exception 'accepted_private_ip';
 exception when others then if sqlerrm<>'invalid_url' then raise; end if; end;

 begin
   perform public.jeem_social(a,'showcase','{"data":{"nowPlaying":{"title":"T","cover":"https://172.20.0.1/x.png"}}}');
   raise exception 'accepted_rfc1918_172';
 exception when others then if sqlerrm<>'invalid_url' then raise; end if; end;

 begin
   perform public.jeem_social(a,'showcase','{"data":{"nowPlaying":{"title":"T","cover":"https://[::1]/x.png"}}}');
   raise exception 'accepted_ipv6_loopback';
 exception when others then if sqlerrm<>'invalid_url' then raise; end if; end;

 begin
   perform public.jeem_social(a,'showcase','{"data":{"nowPlaying":{"title":"T","cover":"/api/clear-offline-library"}}}');
   raise exception 'accepted_relative_path';
 exception when others then if sqlerrm<>'invalid_url' then raise; end if; end;

 r:=public.jeem_social(a,'showcase','{"data":{"nowPlaying":{"title":"Starlight","artist":"AC/DC","cover":"https://i.ytimg.com/vi/abc123/hqdefault.jpg"}}}');
 if (r->>'ok')::boolean is distinct from true then raise exception 'valid_showcase_failed'; end if;

 perform public.jeem_social(a,'friends','{}');
 perform public.jeem_social(c,'find','{"query":"Test"}');
 perform public.jeem_social(a,'listen','{"seconds":1000,"plays":1000}');
 perform public.jeem_social(c,'top','{"period":"month"}');
 begin
   perform public.jeem_social(b,'admin','{}');
   raise exception 'accepted_non_owner_admin';
 exception when others then if sqlerrm<>'forbidden' then raise; end if; end;
 if has_table_privilege('anon','jeem.people','SELECT') then raise exception 'direct read'; end if;
end $$;
select 'passed' as social_tests;
rollback;
