--
-- PostgreSQL database dump
--

\restrict kzA1UcBf4r3x5ktkICKdRUnRIqI4IlciaJHwvqHDsrakEIkdoTPHW6YLu80yODN

-- Dumped from database version 18.6 (Debian 18.6-1.pgdg13+2)
-- Dumped by pg_dump version 18.6 (Debian 18.6-1.pgdg13+2)

SET statement_timeout = 0;
SET lock_timeout = 0;
SET idle_in_transaction_session_timeout = 0;
SET transaction_timeout = 0;
SET client_encoding = 'UTF8';
SET standard_conforming_strings = on;
SELECT pg_catalog.set_config('search_path', '', false);
SET check_function_bodies = false;
SET xmloption = content;
SET client_min_messages = warning;
SET row_security = off;

--
-- Name: c_collation; Type: COLLATION; Schema: public; Owner: postgres
--

CREATE COLLATION public.c_collation (provider = libc, locale = 'C');


ALTER COLLATION public.c_collation OWNER TO postgres;

--
-- Name: nd_collation; Type: COLLATION; Schema: public; Owner: postgres
--

CREATE COLLATION public.nd_collation (provider = icu, deterministic = false, locale = 'und');


ALTER COLLATION public.nd_collation OWNER TO postgres;

--
-- Name: intarr; Type: DOMAIN; Schema: public; Owner: postgres
--

CREATE DOMAIN public.intarr AS integer[];


ALTER DOMAIN public.intarr OWNER TO postgres;

--
-- Name: arr_holder; Type: TYPE; Schema: public; Owner: postgres
--

CREATE TYPE public.arr_holder AS (
	label text,
	arr public.intarr[]
);


ALTER TYPE public.arr_holder OWNER TO postgres;

--
-- Name: base_domain; Type: DOMAIN; Schema: public; Owner: postgres
--

CREATE DOMAIN public.base_domain AS integer;


ALTER DOMAIN public.base_domain OWNER TO postgres;

--
-- Name: box_domain; Type: DOMAIN; Schema: public; Owner: postgres
--

CREATE DOMAIN public.box_domain AS box;


ALTER DOMAIN public.box_domain OWNER TO postgres;

--
-- Name: point2d; Type: TYPE; Schema: public; Owner: postgres
--

CREATE TYPE public.point2d AS (
	x integer,
	y text
);


ALTER TYPE public.point2d OWNER TO postgres;

--
-- Name: boxed_point; Type: TYPE; Schema: public; Owner: postgres
--

CREATE TYPE public.boxed_point AS (
	label text,
	pt public.point2d
);


ALTER TYPE public.boxed_point OWNER TO postgres;

--
-- Name: collated_pair; Type: TYPE; Schema: public; Owner: postgres
--

CREATE TYPE public.collated_pair AS (
	plain text,
	c text COLLATE pg_catalog."C"
);


ALTER TYPE public.collated_pair OWNER TO postgres;

--
-- Name: dated; Type: TYPE; Schema: public; Owner: postgres
--

CREATE TYPE public.dated AS (
	label text,
	d date
);


ALTER TYPE public.dated OWNER TO postgres;

--
-- Name: derived_domain; Type: DOMAIN; Schema: public; Owner: postgres
--

CREATE DOMAIN public.derived_domain AS public.base_domain NOT NULL;


ALTER DOMAIN public.derived_domain OWNER TO postgres;

--
-- Name: empty_comp; Type: TYPE; Schema: public; Owner: postgres
--

CREATE TYPE public.empty_comp AS (
);


ALTER TYPE public.empty_comp OWNER TO postgres;

--
-- Name: empty_enum; Type: TYPE; Schema: public; Owner: postgres
--

CREATE TYPE public.empty_enum AS ENUM (
);


ALTER TYPE public.empty_enum OWNER TO postgres;

--
-- Name: mood; Type: TYPE; Schema: public; Owner: postgres
--

CREATE TYPE public.mood AS ENUM (
    'sad',
    'ok',
    'happy',
    'has space',
    'has,comma',
    'has''quote'
);


ALTER TYPE public.mood OWNER TO postgres;

--
-- Name: mybase; Type: SHELL TYPE; Schema: public; Owner: postgres
--

CREATE TYPE public.mybase;


--
-- Name: mybase_in(cstring); Type: FUNCTION; Schema: public; Owner: postgres
--

CREATE FUNCTION public.mybase_in(cstring) RETURNS public.mybase
    LANGUAGE internal IMMUTABLE STRICT
    AS $$textin$$;


ALTER FUNCTION public.mybase_in(cstring) OWNER TO postgres;

--
-- Name: mybase_out(public.mybase); Type: FUNCTION; Schema: public; Owner: postgres
--

CREATE FUNCTION public.mybase_out(public.mybase) RETURNS cstring
    LANGUAGE internal IMMUTABLE STRICT
    AS $$textout$$;


ALTER FUNCTION public.mybase_out(public.mybase) OWNER TO postgres;

--
-- Name: mybase; Type: TYPE; Schema: public; Owner: postgres
--

CREATE TYPE public.mybase (
    INTERNALLENGTH = variable,
    INPUT = public.mybase_in,
    OUTPUT = public.mybase_out,
    ALIGNMENT = int4,
    STORAGE = extended
);


ALTER TYPE public.mybase OWNER TO postgres;

--
-- Name: myrange; Type: TYPE; Schema: public; Owner: postgres
--

CREATE TYPE public.myrange AS RANGE (
    subtype = double precision,
    multirange_type_name = public.myrange_multi
);


ALTER TYPE public.myrange OWNER TO postgres;

--
-- Name: pointdom; Type: DOMAIN; Schema: public; Owner: postgres
--

CREATE DOMAIN public.pointdom AS public.point2d;


ALTER DOMAIN public.pointdom OWNER TO postgres;

--
-- Name: rangedom; Type: DOMAIN; Schema: public; Owner: postgres
--

CREATE DOMAIN public.rangedom AS public.myrange;


ALTER DOMAIN public.rangedom OWNER TO postgres;

--
-- Name: shellonly; Type: TYPE; Schema: public; Owner: postgres
--

CREATE TYPE public.shellonly;


ALTER TYPE public.shellonly OWNER TO postgres;

--
-- Name: tagged; Type: TYPE; Schema: public; Owner: postgres
--

CREATE TYPE public.tagged AS (
	label text,
	tags text[]
);


ALTER TYPE public.tagged OWNER TO postgres;

--
-- Name: text_c; Type: DOMAIN; Schema: public; Owner: postgres
--

CREATE DOMAIN public.text_c AS text COLLATE pg_catalog."C";


ALTER DOMAIN public.text_c OWNER TO postgres;

--
-- Name: textrange; Type: TYPE; Schema: public; Owner: postgres
--

CREATE TYPE public.textrange AS RANGE (
    subtype = text,
    multirange_type_name = public.textmultirange,
    collation = pg_catalog."C"
);


ALTER TYPE public.textrange OWNER TO postgres;

SET default_tablespace = '';

SET default_table_access_method = heap;

--
-- Name: t_array; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.t_array (
    id integer NOT NULL,
    v_empty integer[],
    v_with_null integer[],
    v_null_array integer[],
    v_text_special text[],
    v_enum_array public.mood[]
);


ALTER TABLE public.t_array OWNER TO postgres;

--
-- Name: t_array_shape; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.t_array_shape (
    id integer NOT NULL,
    v_multidim integer[],
    v_mixed_dim integer[],
    v_lbound integer[]
);


ALTER TABLE public.t_array_shape OWNER TO postgres;

--
-- Name: t_array_spelling; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.t_array_spelling (
    id integer NOT NULL,
    v_bounded integer[],
    v_bounded_2d integer[],
    v_array_kw integer[],
    v_array_kw_n integer[]
);


ALTER TABLE public.t_array_spelling OWNER TO postgres;

--
-- Name: t_base_type; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.t_base_type (
    id integer NOT NULL,
    v_mybase public.mybase,
    v_mybase_array public.mybase[]
);


ALTER TABLE public.t_base_type OWNER TO postgres;

--
-- Name: t_bit; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.t_bit (
    id integer NOT NULL,
    v_bit bit(1),
    v_bit3 bit(3),
    v_varbit bit varying,
    v_varbit5 bit varying(5),
    v_bit_any "bit"
);


ALTER TABLE public.t_bit OWNER TO postgres;

--
-- Name: t_bytea; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.t_bytea (
    id integer NOT NULL,
    v_bytea bytea
);


ALTER TABLE public.t_bytea OWNER TO postgres;

--
-- Name: t_collate; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.t_collate (
    id integer NOT NULL,
    v_text_c text COLLATE pg_catalog."C",
    v_text_locale text COLLATE pg_catalog."en_US.utf8",
    v_text_ucs text COLLATE pg_catalog.ucs_basic,
    v_name name,
    v_domain_c public.text_c,
    v_pair public.collated_pair,
    v_text_def text DEFAULT 'x'::text COLLATE pg_catalog."C",
    v_user text COLLATE public.c_collation,
    v_nd text COLLATE public.nd_collation,
    v_src text,
    v_gen_nn text GENERATED ALWAYS AS (upper(COALESCE(v_src, ''::text))) STORED NOT NULL COLLATE pg_catalog."C"
);


ALTER TABLE public.t_collate OWNER TO postgres;

--
-- Name: t_composite; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.t_composite (
    id integer NOT NULL,
    v_point public.point2d,
    v_points public.point2d[],
    v_tagged public.tagged,
    v_empty_comp public.empty_comp
);


ALTER TABLE public.t_composite OWNER TO postgres;

--
-- Name: t_composite_matrix; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.t_composite_matrix (
    id integer NOT NULL,
    v_tagged public.tagged
);


ALTER TABLE public.t_composite_matrix OWNER TO postgres;

--
-- Name: t_date; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.t_date (
    id integer NOT NULL,
    v_date date
);


ALTER TABLE public.t_date OWNER TO postgres;

--
-- Name: t_delimiter; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.t_delimiter (
    id integer NOT NULL,
    v_box_domain public.box_domain,
    v_box_domain_array public.box_domain[]
);


ALTER TABLE public.t_delimiter OWNER TO postgres;

--
-- Name: t_enum_domain; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.t_enum_domain (
    id integer NOT NULL,
    v_mood public.mood,
    v_domain public.derived_domain,
    v_empty_enum public.empty_enum
);


ALTER TABLE public.t_enum_domain OWNER TO postgres;

--
-- Name: t_extremes; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.t_extremes (
    id integer NOT NULL,
    v_smallint smallint,
    v_integer integer,
    v_bigint bigint,
    v_oid oid,
    v_boolean boolean,
    v_real real,
    v_double double precision,
    v_numeric38 numeric(38,0),
    v_numeric76 numeric(76,0),
    v_date date,
    v_ts timestamp without time zone,
    v_tstz timestamp with time zone,
    v_time time without time zone,
    v_interval interval,
    v_uuid uuid,
    v_bytea bytea,
    v_int2vector int2vector
);


ALTER TABLE public.t_extremes OWNER TO postgres;

--
-- Name: t_extremes_nested; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.t_extremes_nested (
    id integer NOT NULL,
    v_date_array date[],
    v_daterange daterange,
    v_dated public.dated,
    v_interval_array interval[]
);


ALTER TABLE public.t_extremes_nested OWNER TO postgres;

--
-- Name: t_float; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.t_float (
    id integer NOT NULL,
    v_real real,
    v_double double precision
);


ALTER TABLE public.t_float OWNER TO postgres;

--
-- Name: t_int; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.t_int (
    id integer NOT NULL,
    v_smallint smallint,
    v_integer integer,
    v_bigint bigint
);


ALTER TABLE public.t_int OWNER TO postgres;

--
-- Name: t_int2vector; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.t_int2vector (
    id integer NOT NULL,
    v_vec int2vector
);


ALTER TABLE public.t_int2vector OWNER TO postgres;

--
-- Name: t_interval; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.t_interval (
    id integer NOT NULL,
    v_interval interval
);


ALTER TABLE public.t_interval OWNER TO postgres;

--
-- Name: t_json; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.t_json (
    id integer NOT NULL,
    v_json json,
    v_jsonb jsonb
);


ALTER TABLE public.t_json OWNER TO postgres;

--
-- Name: t_multirange; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.t_multirange (
    id integer NOT NULL,
    v_int4multirange int4multirange,
    v_myrange_multi public.myrange_multi
);


ALTER TABLE public.t_multirange OWNER TO postgres;

--
-- Name: t_nested_array; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.t_nested_array (
    id integer NOT NULL,
    v_nested_array public.intarr[],
    v_arr_holder public.arr_holder,
    v_pointdom public.pointdom,
    v_pointdom_array public.pointdom[],
    v_boxed_point public.boxed_point,
    v_myrange_array public.myrange[],
    v_rangedom public.rangedom
);


ALTER TABLE public.t_nested_array OWNER TO postgres;

--
-- Name: t_net; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.t_net (
    id integer NOT NULL,
    v_inet inet,
    v_cidr cidr,
    v_macaddr macaddr,
    v_macaddr8 macaddr8
);


ALTER TABLE public.t_net OWNER TO postgres;

--
-- Name: t_numeric; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.t_numeric (
    id integer NOT NULL,
    v_typed numeric(38,10),
    v_typed39 numeric(39,10),
    v_small numeric(10,2),
    v_untyped numeric
);


ALTER TABLE public.t_numeric OWNER TO postgres;

--
-- Name: t_oid; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.t_oid (
    id integer NOT NULL,
    v_oid oid
);


ALTER TABLE public.t_oid OWNER TO postgres;

--
-- Name: t_range; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.t_range (
    id integer NOT NULL,
    v_range int4range
);


ALTER TABLE public.t_range OWNER TO postgres;

--
-- Name: t_text; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.t_text (
    id integer NOT NULL,
    v_text text,
    v_varchar character varying(10),
    v_char character(10)
);


ALTER TABLE public.t_text OWNER TO postgres;

--
-- Name: t_text_range; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.t_text_range (
    id integer NOT NULL,
    v_textrange public.textrange
);


ALTER TABLE public.t_text_range OWNER TO postgres;

--
-- Name: t_time; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.t_time (
    id integer NOT NULL,
    v_time time without time zone,
    v_timetz time with time zone
);


ALTER TABLE public.t_time OWNER TO postgres;

--
-- Name: t_timestamp; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.t_timestamp (
    id integer NOT NULL,
    v_ts timestamp without time zone,
    v_tstz timestamp with time zone
);


ALTER TABLE public.t_timestamp OWNER TO postgres;

--
-- Name: t_type_spelling; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.t_type_spelling (
    id integer NOT NULL,
    v_ts3 timestamp(3) without time zone,
    v_tstz0 timestamp(0) with time zone,
    v_time3 time(3) without time zone,
    v_timetz2 time(2) with time zone,
    v_ym interval year to month,
    v_ds2 interval day to second(2),
    v_bpchar bpchar
);


ALTER TABLE public.t_type_spelling OWNER TO postgres;

--
-- Name: t_user_range; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.t_user_range (
    id integer NOT NULL,
    v_myrange public.myrange
);


ALTER TABLE public.t_user_range OWNER TO postgres;

--
-- Name: t_uuid; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.t_uuid (
    id integer NOT NULL,
    v_uuid uuid
);


ALTER TABLE public.t_uuid OWNER TO postgres;

--
-- Name: t_v18_columns; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.t_v18_columns (
    id integer NOT NULL,
    v_named text CONSTRAINT t_v18_named_present NOT NULL COLLATE pg_catalog."C",
    v_no_inherit text NOT NULL NO INHERIT COLLATE pg_catalog."C",
    v_virtual text GENERATED ALWAYS AS (upper(v_named)) COLLATE pg_catalog."C",
    v_virtual_len integer GENERATED ALWAYS AS (length(v_no_inherit)),
    v_after date
);


ALTER TABLE public.t_v18_columns OWNER TO postgres;

--
-- Name: CONSTRAINT t_v18_named_present ON t_v18_columns; Type: COMMENT; Schema: public; Owner: postgres
--

COMMENT ON CONSTRAINT t_v18_named_present ON public.t_v18_columns IS 'a named not-null constraint';


--
-- Data for Name: t_array; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.t_array VALUES (1, '{}', '{NULL}', NULL, '{"a,b","c{d}","e\"f","g\\h"}', '{sad,"has space","has,comma",has''quote}') ON CONFLICT DO NOTHING;
INSERT INTO public.t_array VALUES (2, '{1,2,3}', '{1,NULL,3}', '{1,2}', '{NULL,plain}', '{NULL,ok}') ON CONFLICT DO NOTHING;


--
-- Data for Name: t_array_shape; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.t_array_shape VALUES (1, '{{1,2},{3,4}}', '{1,2}', '[0:2]={7,8,9}') ON CONFLICT DO NOTHING;
INSERT INTO public.t_array_shape VALUES (2, NULL, '{{1,2},{3,4}}', '[-1:0]={10,11}') ON CONFLICT DO NOTHING;
INSERT INTO public.t_array_shape VALUES (3, '{{5,6},{7,8}}', NULL, NULL) ON CONFLICT DO NOTHING;


--
-- Data for Name: t_array_spelling; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.t_array_spelling VALUES (1, '{1,2,3,4}', '{5,6}', '{7,8}', '{9}') ON CONFLICT DO NOTHING;
INSERT INTO public.t_array_spelling VALUES (2, '{}', NULL, '{NULL,10}', '{}') ON CONFLICT DO NOTHING;
INSERT INTO public.t_array_spelling VALUES (3, NULL, NULL, NULL, NULL) ON CONFLICT DO NOTHING;


--
-- Data for Name: t_base_type; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.t_base_type VALUES (1, 'hello', '{hello,"a,b"}') ON CONFLICT DO NOTHING;
INSERT INTO public.t_base_type VALUES (2, NULL, NULL) ON CONFLICT DO NOTHING;


--
-- Data for Name: t_bit; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.t_bit VALUES (1, B'1', B'101', B'', B'10101', B'1100110011') ON CONFLICT DO NOTHING;
INSERT INTO public.t_bit VALUES (2, B'0', B'000', B'1010101010101010101010101010101010101010', B'1', B'1') ON CONFLICT DO NOTHING;
INSERT INTO public.t_bit VALUES (3, NULL, NULL, NULL, NULL, NULL) ON CONFLICT DO NOTHING;


--
-- Data for Name: t_bytea; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.t_bytea VALUES (1, '\x') ON CONFLICT DO NOTHING;
INSERT INTO public.t_bytea VALUES (2, NULL) ON CONFLICT DO NOTHING;
INSERT INTO public.t_bytea VALUES (3, '\xdeadbeef00ff') ON CONFLICT DO NOTHING;
INSERT INTO public.t_bytea VALUES (4, '\x5c6261636b736c617368') ON CONFLICT DO NOTHING;


--
-- Data for Name: t_collate; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.t_collate VALUES (1, 'A', 'A', 'A', 'A', 'A', '(A,A)', 'A', 'A', 'A', 'A', DEFAULT) ON CONFLICT DO NOTHING;
INSERT INTO public.t_collate VALUES (2, 'a', 'a', 'a', 'a', 'a', '(a,a)', 'a', 'a', 'a', 'a', DEFAULT) ON CONFLICT DO NOTHING;
INSERT INTO public.t_collate VALUES (3, 'B', 'B', 'B', 'B', 'B', '(B,B)', 'B', 'B', 'B', 'B', DEFAULT) ON CONFLICT DO NOTHING;
INSERT INTO public.t_collate VALUES (4, 'é', 'é', 'é', 'é', 'é', '(é,é)', 'é', 'é', 'é', 'é', DEFAULT) ON CONFLICT DO NOTHING;
INSERT INTO public.t_collate VALUES (5, 'f', 'f', 'f', 'f', 'f', '(f,f)', 'f', 'f', 'f', 'f', DEFAULT) ON CONFLICT DO NOTHING;
INSERT INTO public.t_collate VALUES (6, '_x', '_x', '_x', '_x', '_x', '(_x,_x)', '_x', '_x', '_x', '_x', DEFAULT) ON CONFLICT DO NOTHING;
INSERT INTO public.t_collate VALUES (7, 'ax', 'ax', 'ax', 'ax', 'ax', '(ax,ax)', 'ax', 'ax', 'ax', 'ax', DEFAULT) ON CONFLICT DO NOTHING;
INSERT INTO public.t_collate VALUES (8, '', '', '', '', '', '("","")', '', '', '', '', DEFAULT) ON CONFLICT DO NOTHING;
INSERT INTO public.t_collate VALUES (9, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, DEFAULT) ON CONFLICT DO NOTHING;


--
-- Data for Name: t_composite; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.t_composite VALUES (1, '(1,"a,b""c")', '{"(1,\"a,b\"\"c\")","(2,plain)"}', '("a,b","{""x\\""y"",""p q"",NULL}")', '()') ON CONFLICT DO NOTHING;
INSERT INTO public.t_composite VALUES (2, NULL, NULL, NULL, NULL) ON CONFLICT DO NOTHING;
INSERT INTO public.t_composite VALUES (3, '(,"")', '{NULL,"(3,)"}', '("",{})', '()') ON CONFLICT DO NOTHING;


--
-- Data for Name: t_composite_matrix; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.t_composite_matrix VALUES (1, '(a,"{x,y}")') ON CONFLICT DO NOTHING;
INSERT INTO public.t_composite_matrix VALUES (2, '(b,{p})') ON CONFLICT DO NOTHING;
INSERT INTO public.t_composite_matrix VALUES (3, NULL) ON CONFLICT DO NOTHING;
INSERT INTO public.t_composite_matrix VALUES (4, '(c,"{q,NULL}")') ON CONFLICT DO NOTHING;
INSERT INTO public.t_composite_matrix VALUES (5, '(d,{})') ON CONFLICT DO NOTHING;
INSERT INTO public.t_composite_matrix VALUES (6, '(m,"{{a,b},{c,d}}")') ON CONFLICT DO NOTHING;
INSERT INTO public.t_composite_matrix VALUES (7, '(e,{r})') ON CONFLICT DO NOTHING;
INSERT INTO public.t_composite_matrix VALUES (8, NULL) ON CONFLICT DO NOTHING;
INSERT INTO public.t_composite_matrix VALUES (9, '(f,"{s,t}")') ON CONFLICT DO NOTHING;
INSERT INTO public.t_composite_matrix VALUES (10, '(g,{u})') ON CONFLICT DO NOTHING;
INSERT INTO public.t_composite_matrix VALUES (11, '(h,)') ON CONFLICT DO NOTHING;


--
-- Data for Name: t_date; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.t_date VALUES (1, 'infinity') ON CONFLICT DO NOTHING;
INSERT INTO public.t_date VALUES (2, '-infinity') ON CONFLICT DO NOTHING;
INSERT INTO public.t_date VALUES (3, '0001-01-01') ON CONFLICT DO NOTHING;
INSERT INTO public.t_date VALUES (4, '9999-12-31') ON CONFLICT DO NOTHING;
INSERT INTO public.t_date VALUES (5, '0044-01-01 BC') ON CONFLICT DO NOTHING;
INSERT INTO public.t_date VALUES (6, '10000-01-01') ON CONFLICT DO NOTHING;
INSERT INTO public.t_date VALUES (7, NULL) ON CONFLICT DO NOTHING;


--
-- Data for Name: t_delimiter; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.t_delimiter VALUES (1, '(1,1),(0,0)', '{(1,1),(0,0);(3,3),(2,2)}') ON CONFLICT DO NOTHING;
INSERT INTO public.t_delimiter VALUES (2, NULL, NULL) ON CONFLICT DO NOTHING;


--
-- Data for Name: t_enum_domain; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.t_enum_domain VALUES (1, 'sad', 5, NULL) ON CONFLICT DO NOTHING;
INSERT INTO public.t_enum_domain VALUES (2, 'has space', 0, NULL) ON CONFLICT DO NOTHING;
INSERT INTO public.t_enum_domain VALUES (3, 'has,comma', -5, NULL) ON CONFLICT DO NOTHING;
INSERT INTO public.t_enum_domain VALUES (4, 'has''quote', 100, NULL) ON CONFLICT DO NOTHING;


--
-- Data for Name: t_extremes; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.t_extremes VALUES (1, -32768, -2147483648, -9223372036854775808, 0, false, -3.4028235e+38, -1.7976931348623157e+308, -99999999999999999999999999999999999999, -9999999999999999999999999999999999999999999999999999999999999999999999999999, '4714-11-24 BC', '4714-11-24 00:00:00 BC', '4714-11-24 00:00:00+00 BC', '00:00:00', '-178956970 years -8 mons', '00000000-0000-0000-0000-000000000000', '\x', '-32768') ON CONFLICT DO NOTHING;
INSERT INTO public.t_extremes VALUES (2, 32767, 2147483647, 9223372036854775807, 4294967295, true, 3.4028235e+38, 1.7976931348623157e+308, 99999999999999999999999999999999999999, 9999999999999999999999999999999999999999999999999999999999999999999999999999, '5874897-12-31', '294276-12-31 23:59:59.999999', '294276-12-31 23:59:59.999999+00', '24:00:00', '178956970 years 7 mons', 'ffffffff-ffff-ffff-ffff-ffffffffffff', '\xff', '32767') ON CONFLICT DO NOTHING;
INSERT INTO public.t_extremes VALUES (3, NULL, NULL, NULL, NULL, NULL, '-Infinity', '-Infinity', NULL, NULL, '-infinity', '-infinity', '-infinity', NULL, '-2147483648 days', NULL, NULL, NULL) ON CONFLICT DO NOTHING;
INSERT INTO public.t_extremes VALUES (4, NULL, NULL, NULL, NULL, NULL, 'Infinity', 'Infinity', NULL, NULL, 'infinity', 'infinity', 'infinity', NULL, '2147483647 days', NULL, NULL, NULL) ON CONFLICT DO NOTHING;
INSERT INTO public.t_extremes VALUES (5, NULL, NULL, NULL, NULL, NULL, 'NaN', 'NaN', 'NaN', 'NaN', NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL) ON CONFLICT DO NOTHING;
INSERT INTO public.t_extremes VALUES (6, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, '-2562047788:00:54.775807', NULL, NULL, NULL) ON CONFLICT DO NOTHING;
INSERT INTO public.t_extremes VALUES (7, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, '2562047788:00:54.775807', NULL, NULL, NULL) ON CONFLICT DO NOTHING;
INSERT INTO public.t_extremes VALUES (8, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, '2562047:47:16.854776', NULL, NULL, NULL) ON CONFLICT DO NOTHING;
INSERT INTO public.t_extremes VALUES (9, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, '2562047:47:16.854775', NULL, NULL, NULL) ON CONFLICT DO NOTHING;
INSERT INTO public.t_extremes VALUES (10, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, '-2562047:47:16.854776', NULL, NULL, NULL) ON CONFLICT DO NOTHING;
INSERT INTO public.t_extremes VALUES (11, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, '-2562047:47:16.854775', NULL, NULL, NULL) ON CONFLICT DO NOTHING;
INSERT INTO public.t_extremes VALUES (12, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, '294247-01-10 04:00:54.775807', '294247-01-10 04:00:54.775807+00', NULL, NULL, NULL, NULL, NULL) ON CONFLICT DO NOTHING;
INSERT INTO public.t_extremes VALUES (13, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, '294247-01-10 04:00:54.775808', '294247-01-10 04:00:54.775808+00', NULL, NULL, NULL, NULL, NULL) ON CONFLICT DO NOTHING;
INSERT INTO public.t_extremes VALUES (14, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, '262142-12-31', '262142-12-31 23:59:59.999999', '262142-12-31 23:59:59.999999+00', NULL, NULL, NULL, NULL, NULL) ON CONFLICT DO NOTHING;
INSERT INTO public.t_extremes VALUES (15, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, '262143-01-01', '262143-01-01 00:00:00', '262143-01-01 00:00:00+00', NULL, NULL, NULL, NULL, NULL) ON CONFLICT DO NOTHING;
INSERT INTO public.t_extremes VALUES (16, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL) ON CONFLICT DO NOTHING;
INSERT INTO public.t_extremes VALUES (17, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, '-infinity', NULL, NULL, NULL) ON CONFLICT DO NOTHING;
INSERT INTO public.t_extremes VALUES (18, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, 'infinity', NULL, NULL, NULL) ON CONFLICT DO NOTHING;


--
-- Data for Name: t_extremes_nested; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.t_extremes_nested VALUES (1, '{2024-01-01,infinity}', '[2024-01-01,infinity)', '(x,infinity)', '{"1 day",2562047:47:16.854776}') ON CONFLICT DO NOTHING;
INSERT INTO public.t_extremes_nested VALUES (2, '{2024-01-01}', '[2024-01-01,2024-02-01)', '(infinity,2024-01-01)', '{2562047:47:16.854775}') ON CONFLICT DO NOTHING;
INSERT INTO public.t_extremes_nested VALUES (3, NULL, NULL, NULL, NULL) ON CONFLICT DO NOTHING;


--
-- Data for Name: t_float; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.t_float VALUES (1, 'NaN', 'NaN') ON CONFLICT DO NOTHING;
INSERT INTO public.t_float VALUES (2, 'Infinity', 'Infinity') ON CONFLICT DO NOTHING;
INSERT INTO public.t_float VALUES (3, '-Infinity', '-Infinity') ON CONFLICT DO NOTHING;
INSERT INTO public.t_float VALUES (4, -0, -0) ON CONFLICT DO NOTHING;
INSERT INTO public.t_float VALUES (5, 1.1754944e-38, 2.2250738585072014e-308) ON CONFLICT DO NOTHING;
INSERT INTO public.t_float VALUES (6, 3.1415927, 3.14159265358979) ON CONFLICT DO NOTHING;
INSERT INTO public.t_float VALUES (7, NULL, NULL) ON CONFLICT DO NOTHING;


--
-- Data for Name: t_int; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.t_int VALUES (1, -32768, -2147483648, -9223372036854775808) ON CONFLICT DO NOTHING;
INSERT INTO public.t_int VALUES (2, 32767, 2147483647, 9223372036854775807) ON CONFLICT DO NOTHING;
INSERT INTO public.t_int VALUES (3, 0, 0, 0) ON CONFLICT DO NOTHING;
INSERT INTO public.t_int VALUES (4, NULL, NULL, NULL) ON CONFLICT DO NOTHING;


--
-- Data for Name: t_int2vector; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.t_int2vector VALUES (1, '1 2 3') ON CONFLICT DO NOTHING;
INSERT INTO public.t_int2vector VALUES (2, '') ON CONFLICT DO NOTHING;
INSERT INTO public.t_int2vector VALUES (3, '-32768 32767') ON CONFLICT DO NOTHING;
INSERT INTO public.t_int2vector VALUES (4, '0') ON CONFLICT DO NOTHING;
INSERT INTO public.t_int2vector VALUES (5, NULL) ON CONFLICT DO NOTHING;


--
-- Data for Name: t_interval; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.t_interval VALUES (1, '1 year 2 mons 3 days 04:05:06') ON CONFLICT DO NOTHING;
INSERT INTO public.t_interval VALUES (2, '-1 days') ON CONFLICT DO NOTHING;
INSERT INTO public.t_interval VALUES (3, '00:00:00') ON CONFLICT DO NOTHING;
INSERT INTO public.t_interval VALUES (4, '01:30:00') ON CONFLICT DO NOTHING;
INSERT INTO public.t_interval VALUES (5, NULL) ON CONFLICT DO NOTHING;


--
-- Data for Name: t_json; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.t_json VALUES (1, '{"a":1,"b":[1,2,3]}', '{"a": 1, "b": [1, 2, 3]}') ON CONFLICT DO NOTHING;
INSERT INTO public.t_json VALUES (2, 'null', 'null') ON CONFLICT DO NOTHING;
INSERT INTO public.t_json VALUES (3, NULL, NULL) ON CONFLICT DO NOTHING;


--
-- Data for Name: t_multirange; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.t_multirange VALUES (1, '{[1,10)}', '{[1.5,10.5)}') ON CONFLICT DO NOTHING;
INSERT INTO public.t_multirange VALUES (2, '{}', '{}') ON CONFLICT DO NOTHING;
INSERT INTO public.t_multirange VALUES (3, NULL, NULL) ON CONFLICT DO NOTHING;


--
-- Data for Name: t_nested_array; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.t_nested_array VALUES (1, '{"{1,2}","{3}"}', '(L,"{""{1,2}""}")', '(1,"a,b""c")', '{"(1,\"a,b\"\"c\")","(2,plain)"}', '(outer,"(3,""x y"")")', '{"[1.5,10.5)",empty}', '[2.5,3.5)') ON CONFLICT DO NOTHING;
INSERT INTO public.t_nested_array VALUES (2, '{"{}","{5,NULL}"}', '("",)', '(,"")', '{NULL}', '(,)', '{NULL}', NULL) ON CONFLICT DO NOTHING;
INSERT INTO public.t_nested_array VALUES (3, NULL, NULL, NULL, NULL, NULL, NULL, NULL) ON CONFLICT DO NOTHING;


--
-- Data for Name: t_net; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.t_net VALUES (1, '192.168.1.1', '192.168.1.0/24', '08:00:2b:01:02:03', '08:00:2b:01:02:03:04:05') ON CONFLICT DO NOTHING;
INSERT INTO public.t_net VALUES (2, '::1', '::/0', NULL, NULL) ON CONFLICT DO NOTHING;
INSERT INTO public.t_net VALUES (3, NULL, NULL, NULL, NULL) ON CONFLICT DO NOTHING;


--
-- Data for Name: t_numeric; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.t_numeric VALUES (1, 1234567890123456789012345678.1234567890, NULL, NULL, NULL) ON CONFLICT DO NOTHING;
INSERT INTO public.t_numeric VALUES (2, NULL, 123456789.1234567890, NULL, NULL) ON CONFLICT DO NOTHING;
INSERT INTO public.t_numeric VALUES (3, NULL, NULL, 'NaN', 'NaN') ON CONFLICT DO NOTHING;
INSERT INTO public.t_numeric VALUES (4, 0.0000000000, 0.0000000000, 0.00, 0) ON CONFLICT DO NOTHING;
INSERT INTO public.t_numeric VALUES (5, -1.5000000000, -1.5000000000, -1.50, 100.00) ON CONFLICT DO NOTHING;
INSERT INTO public.t_numeric VALUES (6, NULL, NULL, NULL, 12345.6789) ON CONFLICT DO NOTHING;
INSERT INTO public.t_numeric VALUES (7, NULL, NULL, NULL, NULL) ON CONFLICT DO NOTHING;


--
-- Data for Name: t_oid; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.t_oid VALUES (1, 0) ON CONFLICT DO NOTHING;
INSERT INTO public.t_oid VALUES (2, 2147483647) ON CONFLICT DO NOTHING;
INSERT INTO public.t_oid VALUES (3, 2147483648) ON CONFLICT DO NOTHING;
INSERT INTO public.t_oid VALUES (4, 4294967295) ON CONFLICT DO NOTHING;
INSERT INTO public.t_oid VALUES (5, NULL) ON CONFLICT DO NOTHING;


--
-- Data for Name: t_range; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.t_range VALUES (1, '[1,10)') ON CONFLICT DO NOTHING;
INSERT INTO public.t_range VALUES (2, 'empty') ON CONFLICT DO NOTHING;
INSERT INTO public.t_range VALUES (3, '(,5)') ON CONFLICT DO NOTHING;
INSERT INTO public.t_range VALUES (4, NULL) ON CONFLICT DO NOTHING;


--
-- Data for Name: t_text; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.t_text VALUES (1, '', '', '          ') ON CONFLICT DO NOTHING;
INSERT INTO public.t_text VALUES (2, NULL, NULL, NULL) ON CONFLICT DO NOTHING;
INSERT INTO public.t_text VALUES (3, 'hello', 'hello', 'hi        ') ON CONFLICT DO NOTHING;


--
-- Data for Name: t_text_range; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.t_text_range VALUES (1, '["a,b","c""d")') ON CONFLICT DO NOTHING;
INSERT INTO public.t_text_range VALUES (2, '[" lead","trail ")') ON CONFLICT DO NOTHING;
INSERT INTO public.t_text_range VALUES (3, '["",a)') ON CONFLICT DO NOTHING;
INSERT INTO public.t_text_range VALUES (4, '(,z)') ON CONFLICT DO NOTHING;
INSERT INTO public.t_text_range VALUES (5, 'empty') ON CONFLICT DO NOTHING;
INSERT INTO public.t_text_range VALUES (6, NULL) ON CONFLICT DO NOTHING;


--
-- Data for Name: t_time; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.t_time VALUES (1, '24:00:00', '24:00:00+00') ON CONFLICT DO NOTHING;
INSERT INTO public.t_time VALUES (2, '00:00:00.000001', '00:00:00.000001-05') ON CONFLICT DO NOTHING;
INSERT INTO public.t_time VALUES (3, NULL, NULL) ON CONFLICT DO NOTHING;


--
-- Data for Name: t_timestamp; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.t_timestamp VALUES (1, 'infinity', 'infinity') ON CONFLICT DO NOTHING;
INSERT INTO public.t_timestamp VALUES (2, '-infinity', '-infinity') ON CONFLICT DO NOTHING;
INSERT INTO public.t_timestamp VALUES (3, '2024-01-01 00:00:00', '2023-12-31 18:30:00+00') ON CONFLICT DO NOTHING;
INSERT INTO public.t_timestamp VALUES (4, '2024-01-01 00:00:00.123456', '2024-01-01 00:00:00.123456+00') ON CONFLICT DO NOTHING;
INSERT INTO public.t_timestamp VALUES (5, '0001-01-01 00:00:00', '0001-01-01 00:00:00+00') ON CONFLICT DO NOTHING;
INSERT INTO public.t_timestamp VALUES (6, '0044-01-01 00:00:00 BC', '0044-01-01 00:00:00+00 BC') ON CONFLICT DO NOTHING;
INSERT INTO public.t_timestamp VALUES (7, '294276-12-31 23:59:59.999999', '294276-12-31 23:59:59.999999+00') ON CONFLICT DO NOTHING;
INSERT INTO public.t_timestamp VALUES (8, NULL, NULL) ON CONFLICT DO NOTHING;


--
-- Data for Name: t_type_spelling; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.t_type_spelling VALUES (1, '2024-01-01 00:00:00.123', '2024-01-01 00:00:01+00', '12:34:56.789', '12:34:56.79+02', '1 year 2 mons', '3 days 04:05:06.79', 'ab  ') ON CONFLICT DO NOTHING;
INSERT INTO public.t_type_spelling VALUES (2, NULL, NULL, NULL, NULL, NULL, NULL, NULL) ON CONFLICT DO NOTHING;


--
-- Data for Name: t_user_range; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.t_user_range VALUES (1, '[1.5,10.5)') ON CONFLICT DO NOTHING;
INSERT INTO public.t_user_range VALUES (2, 'empty') ON CONFLICT DO NOTHING;
INSERT INTO public.t_user_range VALUES (3, NULL) ON CONFLICT DO NOTHING;


--
-- Data for Name: t_uuid; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.t_uuid VALUES (1, '00000000-0000-0000-0000-000000000000') ON CONFLICT DO NOTHING;
INSERT INTO public.t_uuid VALUES (2, 'a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11') ON CONFLICT DO NOTHING;
INSERT INTO public.t_uuid VALUES (3, NULL) ON CONFLICT DO NOTHING;


--
-- Data for Name: t_v18_columns; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.t_v18_columns VALUES (1, 'alpha', 'beta', DEFAULT, DEFAULT, '2024-01-01') ON CONFLICT DO NOTHING;
INSERT INTO public.t_v18_columns VALUES (2, 'gamma', '', DEFAULT, DEFAULT, NULL) ON CONFLICT DO NOTHING;


--
-- Name: t_array t_array_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--

ALTER TABLE ONLY public.t_array
    ADD CONSTRAINT t_array_pkey PRIMARY KEY (id);


--
-- Name: t_array_shape t_array_shape_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--

ALTER TABLE ONLY public.t_array_shape
    ADD CONSTRAINT t_array_shape_pkey PRIMARY KEY (id);


--
-- Name: t_array_spelling t_array_spelling_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--

ALTER TABLE ONLY public.t_array_spelling
    ADD CONSTRAINT t_array_spelling_pkey PRIMARY KEY (id);


--
-- Name: t_base_type t_base_type_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--

ALTER TABLE ONLY public.t_base_type
    ADD CONSTRAINT t_base_type_pkey PRIMARY KEY (id);


--
-- Name: t_bit t_bit_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--

ALTER TABLE ONLY public.t_bit
    ADD CONSTRAINT t_bit_pkey PRIMARY KEY (id);


--
-- Name: t_bytea t_bytea_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--

ALTER TABLE ONLY public.t_bytea
    ADD CONSTRAINT t_bytea_pkey PRIMARY KEY (id);


--
-- Name: t_collate t_collate_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--

ALTER TABLE ONLY public.t_collate
    ADD CONSTRAINT t_collate_pkey PRIMARY KEY (id);


--
-- Name: t_composite_matrix t_composite_matrix_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--

ALTER TABLE ONLY public.t_composite_matrix
    ADD CONSTRAINT t_composite_matrix_pkey PRIMARY KEY (id);


--
-- Name: t_composite t_composite_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--

ALTER TABLE ONLY public.t_composite
    ADD CONSTRAINT t_composite_pkey PRIMARY KEY (id);


--
-- Name: t_date t_date_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--

ALTER TABLE ONLY public.t_date
    ADD CONSTRAINT t_date_pkey PRIMARY KEY (id);


--
-- Name: t_delimiter t_delimiter_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--

ALTER TABLE ONLY public.t_delimiter
    ADD CONSTRAINT t_delimiter_pkey PRIMARY KEY (id);


--
-- Name: t_enum_domain t_enum_domain_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--

ALTER TABLE ONLY public.t_enum_domain
    ADD CONSTRAINT t_enum_domain_pkey PRIMARY KEY (id);


--
-- Name: t_extremes_nested t_extremes_nested_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--

ALTER TABLE ONLY public.t_extremes_nested
    ADD CONSTRAINT t_extremes_nested_pkey PRIMARY KEY (id);


--
-- Name: t_extremes t_extremes_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--

ALTER TABLE ONLY public.t_extremes
    ADD CONSTRAINT t_extremes_pkey PRIMARY KEY (id);


--
-- Name: t_float t_float_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--

ALTER TABLE ONLY public.t_float
    ADD CONSTRAINT t_float_pkey PRIMARY KEY (id);


--
-- Name: t_int2vector t_int2vector_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--

ALTER TABLE ONLY public.t_int2vector
    ADD CONSTRAINT t_int2vector_pkey PRIMARY KEY (id);


--
-- Name: t_int t_int_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--

ALTER TABLE ONLY public.t_int
    ADD CONSTRAINT t_int_pkey PRIMARY KEY (id);


--
-- Name: t_interval t_interval_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--

ALTER TABLE ONLY public.t_interval
    ADD CONSTRAINT t_interval_pkey PRIMARY KEY (id);


--
-- Name: t_json t_json_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--

ALTER TABLE ONLY public.t_json
    ADD CONSTRAINT t_json_pkey PRIMARY KEY (id);


--
-- Name: t_multirange t_multirange_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--

ALTER TABLE ONLY public.t_multirange
    ADD CONSTRAINT t_multirange_pkey PRIMARY KEY (id);


--
-- Name: t_nested_array t_nested_array_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--

ALTER TABLE ONLY public.t_nested_array
    ADD CONSTRAINT t_nested_array_pkey PRIMARY KEY (id);


--
-- Name: t_net t_net_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--

ALTER TABLE ONLY public.t_net
    ADD CONSTRAINT t_net_pkey PRIMARY KEY (id);


--
-- Name: t_numeric t_numeric_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--

ALTER TABLE ONLY public.t_numeric
    ADD CONSTRAINT t_numeric_pkey PRIMARY KEY (id);


--
-- Name: t_oid t_oid_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--

ALTER TABLE ONLY public.t_oid
    ADD CONSTRAINT t_oid_pkey PRIMARY KEY (id);


--
-- Name: t_range t_range_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--

ALTER TABLE ONLY public.t_range
    ADD CONSTRAINT t_range_pkey PRIMARY KEY (id);


--
-- Name: t_text t_text_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--

ALTER TABLE ONLY public.t_text
    ADD CONSTRAINT t_text_pkey PRIMARY KEY (id);


--
-- Name: t_text_range t_text_range_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--

ALTER TABLE ONLY public.t_text_range
    ADD CONSTRAINT t_text_range_pkey PRIMARY KEY (id);


--
-- Name: t_time t_time_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--

ALTER TABLE ONLY public.t_time
    ADD CONSTRAINT t_time_pkey PRIMARY KEY (id);


--
-- Name: t_timestamp t_timestamp_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--

ALTER TABLE ONLY public.t_timestamp
    ADD CONSTRAINT t_timestamp_pkey PRIMARY KEY (id);


--
-- Name: t_type_spelling t_type_spelling_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--

ALTER TABLE ONLY public.t_type_spelling
    ADD CONSTRAINT t_type_spelling_pkey PRIMARY KEY (id);


--
-- Name: t_user_range t_user_range_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--

ALTER TABLE ONLY public.t_user_range
    ADD CONSTRAINT t_user_range_pkey PRIMARY KEY (id);


--
-- Name: t_uuid t_uuid_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--

ALTER TABLE ONLY public.t_uuid
    ADD CONSTRAINT t_uuid_pkey PRIMARY KEY (id);


--
-- Name: t_v18_columns t_v18_columns_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--

ALTER TABLE ONLY public.t_v18_columns
    ADD CONSTRAINT t_v18_columns_pkey PRIMARY KEY (id);


--
-- PostgreSQL database dump complete
--

\unrestrict kzA1UcBf4r3x5ktkICKdRUnRIqI4IlciaJHwvqHDsrakEIkdoTPHW6YLu80yODN

