begin;
set local role anon;
do $$
declare
 a text:=replace(gen_random_uuid()::text,'-','')||replace(gen_random_uuid()::text,'-','');
 b text:=a||'';
 c text:=a||'';
 pa jsonb; pb jsonb; pc jsonb; r jsonb;
begin
 b:=replace(gen_random_uuid()::text,'-','')||right(a,32);
 c:=replace(gen_random_uuid()::text,'-','')||right(a,32);
 pa:=public.jeem_social(a,'create','{"nick":"Test A"}');
 pb:=public.jeem_social(b,'create','{"nick":"Test B"}');
 pc:=public.jeem_social(c,'create','{"nick":"Test C"}');
 perform public.jeem_social(a,'invite',jsonb_build_object('peer',pb->>'id'));
 perform public.jeem_social(a,'accept',jsonb_build_object('peer',pb->>'id'));
 begin
   perform public.jeem_social(a,'send',jsonb_build_object('peer',pb->>'id','body','test'));
   raise exception 'self accept';
 exception when others then if sqlerrm<>'friends_only' then raise; end if; end;
 perform public.jeem_social(b,'accept',jsonb_build_object('peer',pa->>'id'));
 perform public.jeem_social(a,'send',jsonb_build_object('peer',pb->>'id','body','hello'));
 r:=public.jeem_social(b,'chat',jsonb_build_object('peer',pa->>'id'));
 if r->0->>'body' is distinct from 'hello' then raise exception 'missing'; end if;
 begin
   perform public.jeem_social(c,'chat',jsonb_build_object('peer',pa->>'id'));
   raise exception 'leaked';
 exception when others then if sqlerrm<>'friends_only' then raise; end if; end;
 perform public.jeem_social(b,'remove',jsonb_build_object('peer',pa->>'id'));
 begin
   perform public.jeem_social(a,'chat',jsonb_build_object('peer',pb->>'id'));
   raise exception 'removed';
 exception when others then if sqlerrm<>'friends_only' then raise; end if; end;
 perform public.jeem_social(a,'profile','{"nick":"Test A","ranked":true}');
 perform public.jeem_social(a,'friends','{}');
 perform public.jeem_social(c,'find','{"query":"Test"}');
 perform public.jeem_social(a,'listen','{"seconds":1000,"plays":1000}');
 perform public.jeem_social(c,'top','{"period":"month"}');
 if has_table_privilege('anon','jeem.messages','SELECT') then raise exception 'direct read'; end if;
end $$;
select 'passed' as social_tests;
rollback;
