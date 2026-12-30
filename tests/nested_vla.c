int arrays(int n, int x) {
  int a[n];
  for(int i=0;i<n;i++) a[i]=i+x;
  int v=0;
  for(int i=1;i<n;i++) {
    int b[i];
    for(int j=0;j<i;j++) b[j]=a[j]^i;
    v+=b[x%i];
  }
  return v^a[n-1];
}
