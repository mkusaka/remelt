define ptr @bsearch(ptr %key, ptr %array, i64 %n, i64 %width, ptr %cmp) {
entry:
  %empty = icmp eq i64 %n, 0
  br i1 %empty, label %miss, label %nonempty
nonempty:
  %zero = icmp eq i64 %width, 0
  br i1 %zero, label %invalid, label %extent
extent:
  %limit = udiv i64 16777216, %width
  %large = icmp ugt i64 %n, %limit
  br i1 %large, label %invalid, label %loop
invalid:
  unreachable
loop:
  %lo = phi i64 [ 0, %extent ], [ %nextlo, %step ]
  %hi = phi i64 [ %n, %extent ], [ %nexthi, %step ]
  %end = icmp eq i64 %lo, %hi
  br i1 %end, label %miss, label %probe
probe:
  %sum = add i64 %lo, %hi
  %mid = lshr i64 %sum, 1
  %index = mul i64 %mid, %width
  %item = getelementptr i8, ptr %array, i64 %index
  %order = call i32 %cmp(ptr %key, ptr %item)
  %found = icmp eq i32 %order, 0
  br i1 %found, label %hit, label %step
step:
  %lower = icmp slt i32 %order, 0
  %after = add i64 %mid, 1
  %nextlo = select i1 %lower, i64 %lo, i64 %after
  %nexthi = select i1 %lower, i64 %mid, i64 %hi
  br label %loop
hit:
  ret ptr %item
miss:
  ret ptr null
}
define void @qsort(ptr %array, i64 %n, i64 %width, ptr %cmp) {
entry:
  %short = icmp ult i64 %n, 2
  br i1 %short, label %done, label %nonempty
nonempty:
  %zero = icmp eq i64 %width, 0
  br i1 %zero, label %invalid, label %extent
extent:
  %limit = udiv i64 16777216, %width
  %large = icmp ugt i64 %n, %limit
  br i1 %large, label %invalid, label %init
invalid:
  unreachable
init:
  %half = lshr i64 %n, 1
  br label %outer
outer:
  %first = phi i64 [ %half, %init ], [ %start, %finish ]
  %length = phi i64 [ %n, %init ], [ %end, %finish ]
  %build = icmp ne i64 %first, 0
  %pred = sub i64 %first, 1
  %last = sub i64 %length, 1
  %start = select i1 %build, i64 %pred, i64 0
  %end = select i1 %build, i64 %length, i64 %last
  br i1 %build, label %sift, label %extract
extract:
  %offset = mul i64 %last, %width
  %tail = getelementptr i8, ptr %array, i64 %offset
  br label %exchange
sift:
  %root = phi i64 [ %start, %outer ], [ %resume, %swap ]
  %twice = shl i64 %root, 1
  %left = add i64 %twice, 1
  %leaf = icmp uge i64 %left, %end
  br i1 %leaf, label %finish, label %child
child:
  %lo = mul i64 %left, %width
  %lp = getelementptr i8, ptr %array, i64 %lo
  %right = add i64 %left, 1
  %pair = icmp ult i64 %right, %end
  br i1 %pair, label %choose, label %compare
choose:
  %rp = getelementptr i8, ptr %lp, i64 %width
  %order = call i32 %cmp(ptr %lp, ptr %rp)
  %less = icmp slt i32 %order, 0
  %best = select i1 %less, i64 %right, i64 %left
  %largeptr = select i1 %less, ptr %rp, ptr %lp
  br label %compare
compare:
  %next = phi i64 [ %left, %child ], [ %best, %choose ]
  %below = phi ptr [ %lp, %child ], [ %largeptr, %choose ]
  %pos = mul i64 %root, %width
  %above = getelementptr i8, ptr %array, i64 %pos
  %relation = call i32 %cmp(ptr %above, ptr %below)
  %fixed = icmp sge i32 %relation, 0
  br i1 %fixed, label %finish, label %exchange
exchange:
  %a = phi ptr [ %array, %extract ], [ %above, %compare ]
  %b = phi ptr [ %tail, %extract ], [ %below, %compare ]
  %resume = phi i64 [ 0, %extract ], [ %next, %compare ]
  br label %swap
swap:
  %i = phi i64 [ 0, %exchange ], [ %j, %swap ]
  %ap = getelementptr i8, ptr %a, i64 %i
  %bp = getelementptr i8, ptr %b, i64 %i
  %x = load i8, ptr %ap
  %y = load i8, ptr %bp
  store i8 %x, ptr %bp
  store i8 %y, ptr %ap
  %j = add i64 %i, 1
  %more = icmp ne i64 %j, %width
  br i1 %more, label %swap, label %sift
finish:
  %sorted = icmp eq i64 %end, 1
  br i1 %sorted, label %done, label %outer
done:
  ret void
}
