import {test} from "node:test";
import assert from "node:assert/strict";
import {coordinates, columnName, futureSheet, isSheet} from "../sheet.mjs";

test("grid navigation uses sparse A1 coordinates including the last row and column",()=>{
    for (const i of [1,26,27,52,702,703,16384]) {
        assert.deepEqual(coordinates(columnName(i)+"1048576"),[i,1048576]);
    }
    assert.deepEqual(coordinates(" b5 "),[2,5]);
    assert.deepEqual(coordinates("XFD1"),[16384,1]);
    for (const invalid of ["R-1","A0","XFE1","1B","A01","B1048577","A1:C3"]) {
        assert.equal(coordinates(invalid),null);
    }
});

test("future versions open in Source even with unfamiliar sections",()=>{
    assert.ok(isSheet("root-0/users/BUDGET.SHEET"));
    assert.ok(!isSheet("sheet.md"));
    assert.ok(futureSheet('other: field\r\n"version": 2\r\n'));
    assert.ok(futureSheet("version: 2e0"));
    assert.ok(!futureSheet("version: 1e0"));
    assert.ok(!futureSheet("version: 1\ndata:\n  A2: version"));
});
