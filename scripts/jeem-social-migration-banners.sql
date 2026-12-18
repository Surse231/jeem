-- Migration: Cloud profile banners for friend & community profiles in Jeem.
-- Safe to run on an existing Jeem Supabase database in any order (idempotent).

-- ============================================================================
-- 1. Add banner column & validation constraint to jeem.people
-- ============================================================================
alter table jeem.people
  add column if not exists banner text not null default '';

update jeem.people
set banner = ''
where length(banner) > 65536
   or (banner <> '' and banner !~ '^data:image/(jpeg|webp);base64,[a-zA-Z0-9+/=]+$');

alter table jeem.people drop constraint if exists people_banner_valid;
alter table jeem.people
  add constraint people_banner_valid
  check (
    length(banner) <= 65536
    and (banner = '' or banner ~ '^data:image/(jpeg|webp);base64,[a-zA-Z0-9+/=]+$')
  );

-- ============================================================================
-- 2. Update RPC dispatcher to store & return profile banners
-- ============================================================================
create or replace function jeem.dispatch(token text, action text, args jsonb) returns jsonb
language plpgsql security definer set search_path = '' as $$
declare
  me jeem.people;
  target jeem.people;
  peer uuid;
  hashed bytea;
  result jsonb;
  delta integer;
  count_delta integer;
  period_start date := date_trunc('month',now() at time zone 'UTC')::date;
  rel text;
  m_sec bigint := 0;
  m_plays bigint := 0;
  all_place bigint;
  month_place bigint;
  friends_cnt bigint := 0;
  cleaned_nick text;
  cleaned_showcase jsonb;
  issue text;
  q text;
  q_clean text;
  q_code bigint;
begin
  if token is null
    or token !~ '^[0-9a-f]{64}$'
    or args is null
    or octet_length(args::text) > 96000
    or strpos(args::text, '\u0000') > 0 then
    raise exception 'invalid';
  end if;
  hashed := sha256(convert_to(token,'UTF8'));

  if action='create' then
    cleaned_nick := jeem.clean_nick(args->>'nick');
    issue := jeem.nick_issue(cleaned_nick);
    if issue is not null then raise exception '%', issue; end if;
    insert into jeem.people(secret,nick,avatar,banner)
    values(hashed,cleaned_nick,coalesce(args->>'avatar',''),coalesce(args->>'banner',''));
  end if;

  select * into me from jeem.people where secret=hashed for no key update;
  if me.id is null then raise exception 'unknown_key'; end if;

  if action='profile' then
    cleaned_nick := jeem.clean_nick(coalesce(args->>'nick', me.nick));
    if cleaned_nick is distinct from me.nick then
      issue := jeem.nick_issue(cleaned_nick);
      if issue is not null then raise exception '%', issue; end if;
    end if;
    update jeem.people set
      nick=cleaned_nick,
      avatar=coalesce(args->>'avatar',avatar),
      banner=coalesce(args->>'banner',banner),
      ranked=coalesce((args->>'ranked')::boolean, ranked),
      share_profile=coalesce((args->>'share_profile')::boolean, share_profile),
      showcase=case when coalesce((args->>'share_profile')::boolean, share_profile) then showcase else '{}'::jsonb end,
      checkpoint=case when ranked then checkpoint else now() end
    where id=me.id returning * into me;
  end if;

  if action in ('create','me','profile') then
    return jsonb_build_object(
      'id',me.id,
      'code',me.code,
      'nick',me.nick,
      'avatar',me.avatar,
      'banner',me.banner,
      'ranked',me.ranked,
      'share_profile',me.share_profile
    );

  elsif action='listen' then
    if not me.ranked then return jsonb_build_object('ranked',false); end if;
    delta:=least(120,greatest(0,coalesce((args->>'seconds')::integer,0)),floor(extract(epoch from now()-me.checkpoint))::integer);
    count_delta:=least(greatest(0,coalesce((args->>'plays')::integer,0)),greatest(0,((me.seconds+delta)/30-me.plays)::integer),4);
    update jeem.people set seconds=seconds+delta, plays=plays+count_delta,checkpoint=now() where id=me.id;
    insert into jeem.months values(me.id,period_start,delta,count_delta)
      on conflict(person,period) do update set seconds=jeem.months.seconds+delta,plays=jeem.months.plays+count_delta;
    return jsonb_build_object('ranked',true);

  elsif action in ('showcase','set_showcase') then
    if not me.share_profile then return jsonb_build_object('share_profile',false); end if;
    if me.showcase_at is not null and me.showcase_at > now() - interval '30 seconds' then
      return jsonb_build_object('ok',true,'throttled',true);
    end if;
    cleaned_showcase := jeem.clean_showcase(coalesce(args->'data', args->'showcase'));
    update jeem.people set showcase=cleaned_showcase, showcase_at=now() where id=me.id;
    return jsonb_build_object('ok',true);

  elsif action='peer' then
    peer := (args->>'peer')::uuid;
    if peer is null then raise exception 'invalid'; end if;
    select * into target from jeem.people where id=peer;
    if target.id is null then raise exception 'not_found'; end if;

    if target.id = me.id then
      rel := 'self';
    else
      select case when l.accepted then 'friend' when l.sender=me.id then 'sent' else 'incoming' end
      into rel
      from jeem.links l
      where (l.sender=me.id and l.recipient=target.id) or (l.recipient=me.id and l.sender=target.id);
      rel := coalesce(rel, 'other');
    end if;

    select count(*) into friends_cnt
    from jeem.links l
    where l.accepted and (l.sender=target.id or l.recipient=target.id);

    if target.ranked or target.id = me.id then
      select coalesce(m.seconds,0), coalesce(m.plays,0) into m_sec, m_plays
      from jeem.months m where m.person=target.id and m.period=period_start;
    end if;

    if target.ranked and target.seconds > 0 then
      select count(*) + 1 into all_place
      from jeem.people p
      where p.ranked and p.seconds > 0
        and (p.seconds > target.seconds
          or (p.seconds = target.seconds and p.plays > target.plays)
          or (p.seconds = target.seconds and p.plays = target.plays and p.id < target.id));
    end if;

    if target.ranked and m_sec > 0 then
      select count(*) + 1 into month_place
      from jeem.months m
      join jeem.people p on p.id = m.person and p.ranked
      where m.period = period_start and m.seconds > 0
        and (m.seconds > m_sec
          or (m.seconds = m_sec and m.plays > m_plays)
          or (m.seconds = m_sec and m.plays = m_plays and m.person < target.id));
    end if;

    return jsonb_build_object(
      'id', target.id,
      'code', target.code,
      'nick', target.nick,
      'avatar', target.avatar,
      'banner', target.banner,
      'relation', rel,
      'ranked', target.ranked,
      'share_profile', target.share_profile,
      'friends_count', friends_cnt,
      'seconds', case when target.ranked or target.id = me.id then target.seconds else null end,
      'plays', case when target.ranked or target.id = me.id then target.plays else null end,
      'month_seconds', case when target.ranked or target.id = me.id then m_sec else null end,
      'month_plays', case when target.ranked or target.id = me.id then m_plays else null end,
      'place_all', all_place,
      'place_month', month_place,
      'showcase', case when target.share_profile and (rel in ('self','friend') or target.ranked) then target.showcase else null end,
      'showcase_at', case when target.share_profile and (rel in ('self','friend') or target.ranked) then target.showcase_at else null end
    );

  elsif action='top' then
    with totals as (
      select p.id,p.code,p.nick,p.avatar,case when args->>'period'='month' then m.seconds else p.seconds end seconds,
        case when args->>'period'='month' then m.plays else p.plays end plays
      from jeem.people p left join jeem.months m on m.person=p.id and m.period=period_start where p.ranked
    ), board as (select *,row_number() over(order by seconds desc,plays desc,id) place from totals where seconds>0)
    select jsonb_agg(b order by place) into result from board b where place<=30 or id=me.id;

  elsif action='friends' then
    select jsonb_agg(v) into result from (
      select p.id,p.code,p.nick,p.avatar,case when l.accepted then 'friend' when l.sender=me.id then 'sent'
        when l.recipient=me.id then 'incoming' else 'other' end relation
      from jeem.people p join jeem.links l on (l.sender=p.id and l.recipient=me.id) or (l.recipient=p.id and l.sender=me.id)
      where p.id<>me.id
      order by p.nick,p.code
    ) v;

  elsif action='find' then
    q := btrim(coalesce(args->>'query', ''));
    q_clean := regexp_replace(lower(q), '^#\s*', '');
    if q ~ '^#\s*[0-9]{1,18}$' then
      q_code := q_clean::bigint;
      select jsonb_agg(v) into result from (
        select p.id,p.code,p.nick,p.avatar,case when l.accepted then 'friend' when l.sender=me.id then 'sent'
          when l.recipient=me.id then 'incoming' else 'other' end relation
        from jeem.people p left join jeem.links l on (l.sender=p.id and l.recipient=me.id) or (l.recipient=p.id and l.sender=me.id)
        where p.id<>me.id and p.code=q_code
        limit 20
      ) v;
    elsif q ~ '^[0-9]{1,18}$' then
      q_code := q::bigint;
      select jsonb_agg(v) into result from (
        select p.id,p.code,p.nick,p.avatar,case when l.accepted then 'friend' when l.sender=me.id then 'sent'
          when l.recipient=me.id then 'incoming' else 'other' end relation
        from jeem.people p left join jeem.links l on (l.sender=p.id and l.recipient=me.id) or (l.recipient=p.id and l.sender=me.id)
        where p.id<>me.id and (p.code=q_code or (char_length(q)>=2 and strpos(lower(p.nick),q)>0))
        order by (p.code is distinct from q_code), p.nick, p.code
        limit 20
      ) v;
    elsif char_length(q_clean) between 2 and 36 then
      select jsonb_agg(v) into result from (
        select p.id,p.code,p.nick,p.avatar,case when l.accepted then 'friend' when l.sender=me.id then 'sent'
          when l.recipient=me.id then 'incoming' else 'other' end relation
        from jeem.people p left join jeem.links l on (l.sender=p.id and l.recipient=me.id) or (l.recipient=p.id and l.sender=me.id)
        where p.id<>me.id and (strpos(lower(p.nick),lower(q))>0 or strpos(lower(p.nick),q_clean)>0)
        order by p.nick, p.code
        limit 20
      ) v;
    end if;

  elsif action='invite' then
    peer := (args->>'peer')::uuid;
    if peer is null or peer = me.id then raise exception 'invalid'; end if;
    if me.last_invite>now()-interval '2 seconds' then raise exception 'slow_down'; end if;
    update jeem.people set last_invite=now() where id=me.id;
    insert into jeem.links(sender,recipient) values(me.id,peer) on conflict do nothing;

  elsif action='accept' then
    peer := (args->>'peer')::uuid;
    if peer is null then raise exception 'invalid'; end if;
    update jeem.links set accepted=true where sender=peer and recipient=me.id;

  elsif action='remove' then
    peer := (args->>'peer')::uuid;
    if peer is null then raise exception 'invalid'; end if;
    delete from jeem.links where (sender=me.id and recipient=peer) or (sender=peer and recipient=me.id);

  elsif action='admin' then
    if me.code is distinct from 0 then raise exception 'forbidden'; end if;
    return jsonb_build_object(
      'summary', (
        select jsonb_build_object(
          'total', count(*),
          'ranked', count(*) filter (where p.ranked),
          'unranked', count(*) filter (where not p.ranked),
          'shared', count(*) filter (where p.share_profile),
          'active_7d', count(*) filter (where p.checkpoint > now() - interval '7 days'),
          'total_seconds', coalesce(sum(p.seconds) filter (where p.ranked), 0),
          'total_plays', coalesce(sum(p.plays) filter (where p.ranked), 0)
        )
        from jeem.people p
      ),
      'users', coalesce((
        select jsonb_agg(v order by v.code asc)
        from (
          select
            p.id,
            p.code,
            p.nick,
            p.avatar,
            p.ranked,
            p.share_profile,
            p.seconds,
            p.plays,
            p.checkpoint,
            coalesce(fc.cnt, 0) as friends_count,
            case
              when p.id = me.id then 'self'
              when l.accepted then 'friend'
              when l.sender = me.id then 'sent'
              when l.recipient = me.id then 'incoming'
              else 'other'
            end as relation
          from jeem.people p
          left join jeem.links l
            on (l.sender = p.id and l.recipient = me.id)
            or (l.recipient = p.id and l.sender = me.id)
          left join (
            select u.person, count(*)::bigint as cnt
            from (
              select sender as person from jeem.links where accepted
              union all
              select recipient as person from jeem.links where accepted
            ) u
            group by u.person
          ) fc on fc.person = p.id
          where (
            coalesce(args->>'filter', 'all') = 'all'
            or (args->>'filter' = 'ranked' and p.ranked)
            or (args->>'filter' = 'unranked' and not p.ranked)
          )
          order by p.code asc
          limit least(500, greatest(1, coalesce((args->>'limit')::integer, 250)))
          offset greatest(0, coalesce((args->>'offset')::integer, 0))
        ) v
      ), '[]'::jsonb)
    );

  else raise exception 'invalid'; end if;
  return coalesce(result,'[]'::jsonb);
end $$;
