SELECT CAST("id" AS STRING) AS "kxed_search_key" FROM "orders" WHERE ((POSITION('rust' IN LOWER("title")) > 0 OR POSITION('rust' IN LOWER("body")) > 0)) ORDER BY "id" ASC LIMIT 20 OFFSET 0
