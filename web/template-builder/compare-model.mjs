// Compare text in document order so that moving an unchanged paragraph onto another page
// does not make it look like a deletion and an insertion.
const tokens = (pages) => pages.flatMap((text, index) =>
  (text.normalize("NFC").match(/\S+/gu) ?? []).map(value => ({value, page: index + 1})));

function changes(before, after) {
  let start = 0;
  let lastBefore = before.length;
  let lastAfter = after.length;
  while (start < lastBefore && start < lastAfter && before[start].value === after[start].value) start++;
  while (lastBefore > start && lastAfter > start &&
    before[lastBefore - 1].value === after[lastAfter - 1].value) {
    lastBefore--;
    lastAfter--;
  }
  const left = before.slice(start, lastBefore);
  const right = after.slice(start, lastAfter);
  const chunk = (removed, added) => ({
    before: removed.map(({value}) => value).join(" "),
    after: added.map(({value}) => value).join(" "),
    beforePages: [...new Set(removed.map(({page}) => page))],
    afterPages: [...new Set(added.map(({page}) => page))],
  });
  if (!left.length || !right.length) {
    return { changes: left.length || right.length ? [chunk(left, right)] : [], coarse: false };
  }

  // Limit the allocation. An unusually large rewrite still gets a change with page ranges.
  const width = right.length + 1;
  if ((left.length + 1) * width > 1_000_000) {
    return { changes: [chunk(left, right)], coarse: true };
  }
  const lengths = new Uint32Array((left.length + 1) * width);
  for (let i = left.length - 1; i >= 0; i--) {
    for (let j = right.length - 1; j >= 0; j--) {
      lengths[i * width + j] = left[i].value === right[j].value
        ? 1 + lengths[(i + 1) * width + j + 1]
        : Math.max(lengths[(i + 1) * width + j], lengths[i * width + j + 1]);
    }
  }
  const found = [];
  let removed = [], added = [];
  const flush = () => {
    if (removed.length || added.length) found.push(chunk(removed, added));
    removed = [];
    added = [];
  };
  let i = 0, j = 0;
  while (i < left.length || j < right.length) {
    if (i < left.length && j < right.length && left[i].value === right[j].value) {
      flush();
      i++;
      j++;
    } else if (i < left.length && (j === right.length || lengths[(i + 1) * width + j] >= lengths[i * width + j + 1])) {
      removed.push(left[i++]);
    } else added.push(right[j++]);
  }
  flush();
  return { changes: found, coarse: false };
}

function align(before, after) {
  const normalized = (pages) => pages.map(text => text.normalize("NFC").trim().replace(/\s+/gu, " "));
  const base = normalized(before);
  const current = normalized(after);
  const width = current.length + 1;
  const scores = new Uint32Array((base.length + 1) * width);
  const equal = (i, j) => base[i] && base[i] === current[j];
  for (let i = base.length - 1; i >= 0; i--) {
    for (let j = current.length - 1; j >= 0; j--) {
      scores[i * width + j] = equal(i, j)
        ? 1 + scores[(i + 1) * width + j + 1]
        : Math.max(scores[(i + 1) * width + j], scores[i * width + j + 1]);
    }
  }
  const pairs = [];
  let left = 0, right = 0;
  const gap = (endLeft, endRight) => {
    while (left < endLeft || right < endRight) {
      pairs.push({ before: left < endLeft ? ++left : null, after: right < endRight ? ++right : null });
    }
  };
  let i = 0, j = 0;
  while (i < base.length && j < current.length) {
    if (equal(i, j)) {
      gap(i, j);
      pairs.push({ before: ++i, after: ++j });
      left = i;
      right = j;
    } else if (scores[(i + 1) * width + j] >= scores[i * width + j + 1]) i++;
    else j++;
  }
  gap(base.length, current.length);
  return pairs;
}

export function comparePageText(before, after) {
  if (before.length > 200 || after.length > 200) throw new RangeError("Compare up to 200 pages per revision.");
  const first = tokens(before), second = tokens(after);
  return {
    version: 1,
    beforePages: before.length,
    afterPages: after.length,
    textAvailable: Boolean(first.length || second.length),
    pairs: align(before, after),
    ...changes(first, second),
  };
}
